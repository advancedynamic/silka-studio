//! One page as a module: what it remembers, how it looks, and what it does.

use std::cell::RefCell;

use studio_model::catalog::{Column, ColumnAlign, Series};
use studio_model::{describe_event, Action, Align, Edges, Formula, Justify, Layout, Size, Value};

use crate::action::is_simple;
use crate::code::{number, quoted, Code, Form, Ty};
use crate::lower::{input_type, not, start_constant, Env, Lowered};
use crate::names::Taken;
use crate::plan::{PagePlan, Plan};

/// Functions of a page that are longer than this many characters inside
/// another one get a name of their own.
const LONG: usize = 700;

pub struct PageCode<'a> {
    pub plan: &'a Plan<'a>,
    pub page: &'a PagePlan<'a>,
    /// Functions in the order they were asked for.
    functions: RefCell<Vec<(Section, String)>>,
    names: RefCell<Taken>,
    started: RefCell<Vec<String>>,
    /// What lies above the page, from the back to the front.
    overlays: RefCell<Vec<String>>,
    /// What the rows of the lists on the page are.
    row_types: RefCell<Vec<(usize, Ty)>>,
    /// Functions that turned out to be better known under another name.
    renamed: RefCell<Vec<(String, String)>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Section {
    Views,
    Values,
    Events,
}

/// Where a component is, for its size and its state.
#[derive(Clone)]
struct Spot<'a> {
    env: Env<'a>,
    flow: Flow,
    wide: bool,
    high: bool,
    /// The condition under which it can be used.
    enabled: Option<String>,
    /// The width of the children is decided by the container.
    stretched: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Flow {
    Column,
    Row,
    Cell,
}

/// A view that is being put together.
struct Part {
    lets: Vec<String>,
    view: String,
    /// It becomes a function of its own.
    named: bool,
}

impl Part {
    fn new(view: impl Into<String>) -> Self {
        Self {
            lets: Vec::new(),
            view: view.into(),
            named: false,
        }
    }

    fn named(mut self) -> Self {
        self.named = true;
        self
    }
}

/// A function on its way. `app`, `item` and `place` become parameters when the
/// body uses them.
pub struct Function<'t> {
    pub doc: String,
    pub start: &'t str,
    pub name: String,
    pub params: &'t [(&'t str, String)],
    pub result: String,
    pub body: String,
}

/// Whether a name is used as a word of its own: not as a field, and not in a
/// text. `{name}` in the pattern of `format!` counts.
pub fn uses(code: &str, name: &str) -> bool {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let mut before = ' ';
    let mut quoted = false;
    let mut rest = code;
    while let Some(c) = rest.chars().next() {
        if quoted {
            match c {
                '\\' => {
                    let mut chars = rest.chars();
                    chars.nth(1);
                    rest = chars.as_str();
                    before = ' ';
                    continue;
                }
                '"' => quoted = false,
                '{' if before != '{' => {
                    let inner = rest[1..].split(['}', ':']).next().unwrap_or_default();
                    if inner == name {
                        return true;
                    }
                }
                _ => {}
            }
        } else if c == '"' {
            quoted = true;
        } else if rest.starts_with(name) && !word(before) && before != '.' {
            let after = rest[name.len()..].chars();
            let after = after.clone().next().unwrap_or(' ');
            // `Struct { name: … }` is a field, but `name::function` is not.
            let field = after == ':' && !rest[name.len()..].starts_with("::");
            if !word(after) && !field {
                return true;
            }
        }
        before = c;
        rest = &rest[c.len_utf8()..];
    }
    false
}

pub use uses as mentions;

/// A comment in lines of a readable length.
pub fn comment(sign: &str, text: &str) -> String {
    let mut out = String::new();
    for paragraph in text.lines() {
        let mut line = String::new();
        for word in paragraph.split_whitespace() {
            if !line.is_empty() && line.chars().count() + word.chars().count() + 1 > 72 {
                out.push_str(&format!("{sign} {line}\n"));
                line.clear();
            }
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(word);
        }
        out.push_str(format!("{sign} {line}").trim_end());
        out.push('\n');
    }
    out
}

impl<'a> PageCode<'a> {
    pub fn new(plan: &'a Plan<'a>, page: &'a PagePlan<'a>) -> Self {
        let mut names = Taken::with(&["view", "overlays", "opened", "when_opened"]);
        // The state and the functions of a component share its name, so no
        // other function may take it.
        for node in &page.nodes {
            names.free(&node.ident);
            let kept = node.spec.is_some_and(|spec| spec.is_input());
            for end in ["value", "problem"]
                .iter()
                .filter(|_| kept)
                .chain(&["rows"])
            {
                names.free(&format!("{}_{end}", node.ident));
            }
        }
        Self {
            plan,
            page,
            functions: RefCell::default(),
            names: RefCell::new(names),
            started: RefCell::default(),
            overlays: RefCell::default(),
            renamed: RefCell::default(),
            row_types: RefCell::default(),
        }
    }

    /// The whole module, without its imports.
    pub fn module(&self) -> String {
        let env = Env::on(self.plan, self.page);
        let root = &self.page.nodes[0];
        let layout = &root.node.layout;
        // Something that takes the rest of the window needs a page as high as
        // the window; any other page grows and scrolls.
        let fixed = self
            .page
            .nodes
            .iter()
            .any(|node| needs_height(&node.node.kind) && node.node.layout.height == Size::Fill);
        let spot = Spot {
            env: env.clone(),
            flow: Flow::Column,
            wide: true,
            high: fixed,
            enabled: root
                .node
                .enabled_when
                .as_ref()
                .map(|when| self.condition(&env, 0, "enabled", when)),
            stretched: true,
        };
        let content = self.container(&spot, 0, layout, Flow::Column);
        let content = if fixed {
            format!("{content}.into()")
        } else {
            format!("scroll_view({content}).fill_viewport().into()")
        };
        let view = self.function(Function {
            doc: String::new(),
            start: "pub fn",
            name: "view".into(),
            params: &[],
            result: " -> View".into(),
            body: content,
        });
        let dialogs: Vec<usize> = (0..self.page.nodes.len())
            .filter(|at| self.page.nodes[*at].node.kind == "dialog")
            .collect();
        for at in dialogs {
            self.dialog(&env, at);
        }
        let opened = self.opened();
        let overlays = self.overlays.borrow();
        let overlays = if overlays.is_empty() {
            String::new()
        } else {
            self.function(Function {
                doc: comment(
                    "///",
                    "What opens above the page, from the back to the front.",
                ),
                start: "pub fn",
                name: "overlays".into(),
                params: &[],
                result: " -> Vec<OverlayBuilder>".into(),
                body: overlays_body(&overlays),
            })
        };
        let mut functions = self.functions.borrow().clone();
        functions.sort_by_key(|(section, _)| *section);
        let functions = functions.into_iter().map(|(_, text)| text).collect();
        let start = format!("{view}{overlays}{opened}");
        let functions = used_from(&start, functions);
        let mut module = format!("{}{start}{}", self.state(), functions.concat());
        for (old, new) in self.renamed.borrow().iter() {
            for before in [" ", "(", "!"] {
                module = module.replace(&format!("{before}{old}("), &format!("{before}{new}("));
            }
        }
        module
    }

    pub fn has_overlays(&self) -> bool {
        !self.overlays.borrow().is_empty()
    }

    pub fn has_state(&self) -> bool {
        self.page
            .nodes
            .iter()
            .any(|node| state_type(node.node).is_some())
    }

    /// A function with the parameters its body needs.
    pub fn function(&self, function: Function<'_>) -> String {
        let mut params = Vec::new();
        if uses(&function.body, "app") {
            params.push("app: App".to_string());
        }
        for (name, ty) in function.params {
            if uses(&function.body, name) {
                params.push(format!("{name}: {ty}"));
            }
        }
        format!(
            "\n{}{} {}({}){} {{\n{}\n}}\n",
            function.doc,
            function.start,
            function.name,
            params.join(", "),
            function.result,
            function.body
        )
    }

    pub fn add(&self, section: Section, text: String) {
        self.functions.borrow_mut().push((section, text));
    }

    /// Notes that a function with this name is on its way. False when it is
    /// not the first time.
    pub fn started(&self, name: &str) -> bool {
        let mut started = self.started.borrow_mut();
        let new = !started.iter().any(|known| known == name);
        if new {
            started.push(name.to_string());
        }
        new
    }

    /// What a dialog or input holds now, without a row around it.
    pub fn value_now(&self, at: usize) -> String {
        self.value_of(&Env::on(self.plan, self.page), at)
    }

    /// The label of an input, for the message about what is wrong with it.
    pub fn label_code(&self, env: &Env<'a>, at: usize) -> String {
        let code = self.prop(env, at, "label");
        let text = code.str();
        self.settled(env, at, "label", code, text)
    }

    pub fn free(&self, name: &str) -> String {
        self.names.borrow_mut().free(name)
    }

    /// The struct with everything the page remembers.
    fn state(&self) -> String {
        if !self.has_state() {
            return String::new();
        }
        let mut fields = String::new();
        let mut starts = String::new();
        let mut clear = String::new();
        for node in &self.page.nodes {
            let Some((ty, start)) = state_type(node.node) else {
                continue;
            };
            let ident = &node.ident;
            if node.lists.is_empty() {
                fields.push_str(&format!("pub {ident}: {ty},\n"));
                starts.push_str(&format!("{ident}: {start}(rt),\n"));
                clear.push_str(&format!("self.{ident}.clear();\n"));
            } else {
                fields.push_str(&format!("pub {ident}: PerRow<{ty}>,\n"));
                starts.push_str(&format!("{ident}: PerRow::new(rt, {start}),\n"));
                clear.push_str(&match node.node.kind.as_str() {
                    "table" => {
                        format!("self.{ident}.all().into_iter().for_each(TableMemory::clear);\n")
                    }
                    _ => format!("self.{ident}.clear_all();\n"),
                });
            }
        }
        let clear = match self.plan.sign_in() {
            Some(_) => format!("\n/// Forgets all of it.\npub fn clear(self) {{\n{clear}}}\n"),
            None => String::new(),
        };
        format!(
            "\n/// What the page remembers while the window is open.\n#[derive(Clone, Copy)]\n\
             pub struct State {{\n{fields}}}\n\nimpl State {{\n\
             pub fn new(rt: &Runtime) -> Self {{\nSelf {{\n{starts}}}\n}}\n{clear}}}\n"
        )
    }

    /// What happens when the page is shown, and when another one takes its
    /// place.
    fn opened(&self) -> String {
        let mut out = String::new();
        let mut opened = String::new();
        let mut load = String::new();
        for source in self.shown_sources() {
            let ident = &self.plan.sources[source].ident;
            load.push_str(&format!("app.data.{ident}.load_soon(app);\n"));
        }
        let simple = |doc: &str, name: &str, body: &str| {
            self.function(Function {
                doc: comment("///", doc),
                start: "pub fn",
                name: name.into(),
                params: &[],
                result: String::new(),
                body: body.to_string(),
            })
        };
        if self.plan.sign_in().is_some() && !load.is_empty() {
            let doc = "Loads the data the page shows, unless it is there already.";
            out.push_str(&simple(doc, "load", &load));
            opened.push_str("load(app);\n");
        } else {
            opened.push_str(&load);
        }
        let steps = &self.page.page.on_open;
        if !steps.is_empty() {
            let doc = describe_event("When the page opens", steps, &self.plan.named);
            let env = Env::on(self.plan, self.page);
            let text = self.function(Function {
                doc: comment("///", &format!("{doc}.")),
                start: "async fn",
                name: "when_opened".into(),
                params: &[],
                result: " -> Result".into(),
                body: self.steps(&env, steps, None),
            });
            let app = if text.contains("when_opened(app: App)") {
                "app"
            } else {
                ""
            };
            self.add(Section::Events, text);
            opened.push_str(&format!("app.ui.run_soon(when_opened({app}));\n"));
        }
        if !opened.is_empty() {
            out.push_str(&simple(
                "Runs every time the page is shown.",
                "opened",
                &opened,
            ));
        }
        let mut left = String::new();
        for node in &self.page.nodes {
            let ident = &node.ident;
            let clear = if node.lists.is_empty() {
                "clear"
            } else {
                "clear_all"
            };
            if node.node.kind == "dialog" || is_password(node.node) {
                left.push_str(&format!(
                    "app.pages.{}.{ident}.{clear}();\n",
                    self.page.ident
                ));
            }
        }
        if !left.is_empty() {
            let doc = "Runs when another page takes its place: closes the dialogs and forgets \
                       passwords.";
            out.push_str(&simple(doc, "left", &left));
        }
        out
    }

    /// The data sources whose rows the page shows, so they have to be loaded.
    fn shown_sources(&self) -> Vec<usize> {
        let mut texts: Vec<String> = Vec::new();
        let mut named: Vec<usize> = Vec::new();
        let env = Env::on(self.plan, self.page);
        let page = serde_json::to_value(self.page.page).unwrap_or_default();
        formulas(&page, &mut texts);
        for node in &self.page.nodes {
            if node.spec.is_some_and(|spec| spec.prop("source").is_some()) {
                named.extend(env.source_of(node.node));
            }
        }
        (0..self.plan.sources.len())
            .filter(|at| {
                let name = self.plan.sources[*at].source.name.to_lowercase();
                named.contains(at)
                    || texts.iter().any(|text| {
                        ["rows", "count", "loading", "error"]
                            .iter()
                            .any(|field| text.to_lowercase().contains(&format!("{name}.{field}")))
                    })
            })
            .collect()
    }

    // Values

    /// The name of a component as the person who made it sees it.
    fn title(&self, at: usize) -> String {
        let node = self.page.nodes[at].node;
        let label = ["label", "text", "title"].iter().find_map(|key| {
            let value = node.props.get(*key)?;
            let text = value.as_text()?.trim();
            (!text.is_empty() && text.len() < 40 && !text.contains(['{', '\n']))
                .then(|| text.to_string())
        });
        label.unwrap_or_else(|| node.name.clone())
    }

    pub fn report(&self, at: Option<usize>, message: &str) -> String {
        let place = match at {
            Some(at) => format!(
                "{} / {}",
                self.page.page.name, self.page.nodes[at].node.name
            ),
            None => self.page.page.name.clone(),
        };
        self.plan.todo(place, message)
    }

    /// Takes the code of a formula, or reports why there is none.
    pub fn known(&self, at: Option<usize>, what: &str, code: Lowered) -> Code {
        code.unwrap_or_else(|why| {
            self.report(at, &format!("The formula in “{what}” does not work: {why}"));
            Code::new(
                format!("formula::problem::<Value>({})", quoted(&why)),
                Ty::Val,
            )
            .failing()
        })
    }

    fn prop(&self, env: &Env<'a>, at: usize, key: &str) -> Code {
        let node = &self.page.nodes[at];
        let spec = node.spec.and_then(|spec| spec.prop(key));
        let template = spec.is_some_and(|spec| spec.is_template());
        let what = spec.map_or(key, |spec| spec.title);
        self.known(Some(at), what, env.value(&node.node.prop(key), template))
    }

    /// An expression for a view, which cannot fail. A formula that can gets a
    /// function of its own; when it does fail the view shows nothing.
    fn settled(&self, env: &Env<'a>, at: usize, what: &str, code: Code, text: String) -> String {
        if !code.fails {
            return text;
        }
        let name = self.free(&format!("{}_{what}", self.page.nodes[at].ident));
        let node = self.page.nodes[at].node;
        let source = match (what, node.props.get(what)) {
            ("visible", _) => node.visible_when.as_ref().map(ToString::to_string),
            ("enabled", _) => node.enabled_when.as_ref().map(ToString::to_string),
            (_, Some(Value::Formula(formula))) => Some(formula.to_string()),
            (_, Some(Value::Text(text))) => Some(text.clone()),
            _ => None,
        };
        let doc = source.filter(|source| !source.contains('\n') && source.len() < 90);
        let doc = doc
            .map(|source| format!("/// `{source}`\n"))
            .unwrap_or_default();
        let params = self.row_params(env);
        let params: Vec<(&str, String)> = params
            .iter()
            .map(|(name, ty)| (name.as_str(), ty.clone()))
            .collect();
        let function = self.function(Function {
            doc,
            start: "fn",
            name: name.clone(),
            params: &params,
            result: format!(" -> Result<{}>", code.ty.name()),
            body: match text.strip_suffix('?') {
                // The call has the same type already.
                Some(call) if is_plain_call(call) => call.to_string(),
                _ => match text
                    .strip_prefix("Value::from(if ")
                    .and_then(|t| t.strip_suffix(')'))
                {
                    Some(rest) => format!("let value = if {rest};\nOk(Value::from(value))"),
                    None => format!("Ok({text})"),
                },
            },
        });
        let arguments = self.arguments_of(env, &function);
        self.add(Section::Values, function);
        format!("{name}({arguments}).unwrap_or_default()")
    }

    /// The parameters of a function about a row, for views.
    fn row_params(&self, env: &Env<'a>) -> Vec<(String, String)> {
        let mut params = Vec::new();
        if let Some(item) = &env.item {
            params.push((item.text.clone(), format!("&{}", self.row_type(&item.ty))));
        }
        params.push(("place".into(), "&str".into()));
        params
    }

    pub fn row_type(&self, ty: &Ty) -> String {
        match ty {
            Ty::Row(source) => self.plan.sources[*source].row.clone(),
            other => other.name().to_string(),
        }
    }

    /// The arguments for the parameters a function turned out to have.
    fn arguments_of(&self, env: &Env<'a>, function: &str) -> String {
        let head = head(function);
        let mut arguments = Vec::new();
        if head.contains("app: App") {
            arguments.push("app".to_string());
        }
        if let Some(item) = &env.item {
            if head.contains(&format!("{}: ", item.text)) {
                arguments.push(match item.form {
                    Form::Ref => item.text.clone(),
                    _ => format!("&{}", item.text),
                });
            }
        }
        if head.contains("place: ") {
            arguments.push(env.place.to_string());
        }
        arguments.join(", ")
    }

    /// For something that takes `impl Into<String>`.
    fn text(&self, env: &Env<'a>, at: usize, key: &str) -> String {
        let code = self.prop(env, at, key);
        if code.fails {
            let text = code.string();
            return self.settled(
                env,
                at,
                key,
                Code {
                    ty: Ty::Str,
                    ..code
                },
                text,
            );
        }
        code.to_into()
    }

    /// The same, or nothing when it is the empty text.
    fn some_text(&self, env: &Env<'a>, at: usize, key: &str) -> Option<String> {
        let code = self.prop(env, at, key);
        if code.constant_text() == Some("") || code == Code::empty() {
            return None;
        }
        Some(self.text(env, at, key))
    }

    fn truth(&self, env: &Env<'a>, at: usize, key: &str) -> String {
        let code = self.prop(env, at, key).truth();
        let text = code.text.clone();
        self.settled(env, at, key, code, text)
    }

    /// `Some(true)` or `Some(false)` for a switch without a formula.
    fn constant_truth(&self, at: usize, key: &str) -> Option<bool> {
        self.page.nodes[at].node.prop(key).as_bool()
    }

    fn float(&self, env: &Env<'a>, at: usize, key: &str, ty: &str) -> String {
        let code = self.prop(env, at, key);
        if let Some(crate::code::Constant::Number(value)) = code.constant {
            return number(value);
        }
        let code = code.float();
        let text = code.text.clone();
        let text = self.settled(env, at, key, code, text);
        if ty == "f64" {
            text
        } else {
            format!("({text}) as {ty}")
        }
    }

    fn condition(&self, env: &Env<'a>, at: usize, what: &str, when: &Formula) -> String {
        let code = self
            .known(Some(at), what, env.formula(when.source()))
            .truth();
        let text = code.text.clone();
        self.settled(env, at, what, code, text)
    }

    /// A list of texts, as something that can be iterated.
    fn options(&self, env: &Env<'a>, at: usize, key: &str) -> String {
        if let Value::List(items) = self.page.nodes[at].node.prop(key) {
            let texts: Vec<String> = items.iter().map(|item| quoted(&item.to_text())).collect();
            return format!("[{}]", texts.join(", "));
        }
        let code = self.prop(env, at, key);
        let text = format!("texts({})", code.arg());
        self.settled(
            env,
            at,
            key,
            Code {
                ty: Ty::Strs,
                ..code
            },
            text,
        )
    }

    /// One of the choices of a prop, as Rust.
    fn choice(&self, env: &Env<'a>, at: usize, key: &str, rust: impl Fn(&str) -> String) -> String {
        let node = &self.page.nodes[at];
        let value = node.node.prop(key);
        let spec = node.spec.and_then(|spec| spec.prop(key));
        let options: Vec<&str> = match spec.map(|spec| spec.editor) {
            Some(studio_model::catalog::Editor::Choice(options)) => {
                options.iter().map(|(key, _)| *key).collect()
            }
            _ => Vec::new(),
        };
        let default = spec.map(|spec| spec.default.to_text()).unwrap_or_default();
        if !matches!(value, Value::Formula(_)) {
            let text = value.to_text();
            let known = options.contains(&text.as_str());
            return rust(if known { &text } else { &default });
        }
        let arms: String = options
            .iter()
            .filter(|option| **option != default)
            .map(|option| format!("{} => {},\n", quoted(option), rust(option)))
            .collect();
        let text = self.text(env, at, key);
        let text = if text.starts_with('"') {
            text
        } else {
            format!("{text}.as_str()")
        };
        let last = rust(&default);
        // A function reads better than a `match` in the middle of a view.
        let name = self.free(&format!("{}_{key}", node.ident));
        let params = self.row_params(env);
        let params: Vec<(&str, String)> = params
            .iter()
            .map(|(name, ty)| (name.as_str(), ty.clone()))
            .collect();
        let function = self.function(Function {
            doc: String::new(),
            start: "fn",
            name: name.clone(),
            params: &params,
            result: format!(" -> {}", last.split_once("::").map_or("f32", |(ty, _)| ty)),
            body: format!("match {text} {{\n{arms}_ => {last},\n}}"),
        });
        let arguments = self.arguments_of(env, &function);
        self.add(Section::Values, function);
        format!("{name}({arguments})")
    }

    fn color(&self, env: &Env<'a>, at: usize, key: &str) -> Paint {
        match self.page.nodes[at].node.prop(key) {
            Value::Formula(_) => {
                let text = self.text(env, at, key);
                Paint::Raw(format!(
                    "color_named(&{text}).unwrap_or(active_theme().color.label)"
                ))
            }
            value => paint(&value.to_text()).unwrap_or(Paint::Token("Label".into())),
        }
    }

    fn icon(&self, env: &Env<'a>, at: usize) -> Option<String> {
        match self.page.nodes[at].node.prop("icon") {
            Value::Empty => None,
            Value::Text(name) if name.is_empty() => None,
            Value::Text(name) => Some(icon_name(&name)),
            _ => {
                let text = self.prop(env, at, "icon");
                let text = self.settled(env, at, "icon", text.clone(), text.str());
                Some(format!("icon_named({text})"))
            }
        }
    }

    // Containers

    fn container(&self, spot: &Spot<'a>, at: usize, layout: &Layout, flow: Flow) -> String {
        let node = &self.page.nodes[at];
        let children: Vec<usize> = (0..self.page.nodes.len())
            .filter(|child| self.page.nodes[*child].parent == Some(at))
            .filter(|child| self.page.nodes[*child].node.kind != "dialog")
            .collect();
        let row = flow == Flow::Row;
        // Children that fill the width need nothing more in a column that
        // stretches them all.
        let stretched = layout.align == Align::Stretch
            || !row
                && children.iter().all(|child| {
                    let child = &self.page.nodes[*child].node;
                    child.layout.width == Size::Fill && child.layout.max_width.is_none()
                        || child.kind == "spacer"
                });
        let mut view = String::from("div()");
        if row {
            view.push_str(".flex_row()");
            if self.constant_truth(at, "wrap") == Some(true) {
                view.push_str(".wrap()");
            }
        }
        if !stretched || row {
            view.push_str(match layout.align {
                Align::Start => ".items_start()",
                Align::Center => ".items_center()",
                Align::End => ".items_end()",
                Align::Stretch => "",
            });
        }
        view.push_str(match layout.justify {
            Justify::Start => "",
            Justify::Center => ".justify_center()",
            Justify::End => ".justify_end()",
            Justify::SpaceBetween => ".justify_between()",
            Justify::SpaceAround => ".justify_around()",
            Justify::SpaceEvenly => ".justify_evenly()",
        });
        if let Some(gap) = steps(layout.gap) {
            view.push_str(&match gap {
                Ok(name) => format!(".gap_{name}()"),
                Err(steps) => format!(".gap_steps({})", number(steps)),
            });
        }
        view.push_str(&padding(&layout.padding));
        view.push_str(&look(layout));
        let mut inner = Spot {
            flow,
            stretched,
            ..spot.clone()
        };
        if node.parent.is_some() {
            if let Some(when) = &node.node.enabled_when {
                let own = self.condition(&spot.env, at, "enabled", when);
                inner.enabled = Some(both(spot.enabled.as_deref(), &own));
            }
        }
        for child in children {
            self.add_child(&mut view, &inner, child);
        }
        view
    }

    fn add_child(&self, view: &mut String, spot: &Spot<'a>, child: usize) {
        let text = self.placed(spot, child);
        match &self.page.nodes[child].node.visible_when {
            None => view.push_str(&format!(".child({text})")),
            Some(when) => {
                let when = self.condition(&spot.env, child, "visible", when);
                let when = if !is_one_call(&when) {
                    format!("({when})")
                } else {
                    when
                };
                let text = match text.strip_suffix("()") {
                    Some(name) if is_plain_call(&text) => name.to_string(),
                    _ => format!("|| {text}"),
                };
                view.push_str(&format!(".children({when}.then({text}))"));
            }
        }
    }

    /// A component with its size.
    fn placed(&self, spot: &Spot<'a>, at: usize) -> String {
        let node = &self.page.nodes[at];
        let layout = &node.node.layout;
        let kind = node.node.kind.as_str();
        if kind == "spacer" {
            return "spacer()".into();
        }
        let default_height = needs_height(kind).then_some(match kind {
            "table" => 300.0,
            "split" => 320.0,
            "scroll" => 240.0,
            _ => 260.0,
        });
        let fills_height = layout.height == Size::Fill && (spot.high || spot.flow == Flow::Row);
        let mut inner = spot.clone();
        inner.wide = match layout.width {
            Size::Hug => false,
            Size::Fill => spot.wide,
            Size::Fixed(_) => true,
        };
        inner.high = matches!(layout.height, Size::Fixed(_))
            || layout.height == Size::Fill && spot.high
            || default_height.is_some();
        let part = self.component(&inner, at);
        let mut text = self.inlined(&inner, at, part);
        if let Size::Fixed(height) = layout.height {
            text = format!("high({}, {text})", number(height));
        } else if let (Some(height), false) = (default_height, fills_height && spot.high) {
            text = format!("high({}, {text})", number(height));
        }
        if let Size::Fixed(width) = layout.width {
            return self.filled(spot, layout, format!("wide({}, {text})", number(width)));
        }
        match (layout.width, layout.max_width) {
            (Size::Fill, Some(most)) if spot.wide => {
                let text = format!("up_to({}, {text})", number(most));
                if spot.flow == Flow::Column && !spot.stretched && !fills_height {
                    return text;
                }
                // A box of its own takes the free space, and the component is
                // put where the parent wants its children.
                let align = match node.parent.map(|at| self.page.nodes[at].node.layout.align) {
                    Some(Align::Center) => "items_center",
                    Some(Align::End) => "items_end",
                    _ => "items_start",
                };
                let text = match fills_height && spot.high {
                    true => format!("fill({text})"),
                    false => text,
                };
                self.filled(spot, layout, format!("div().{align}().child({text})"))
            }
            (_, Some(most)) => {
                self.filled(spot, layout, format!("at_most({}, {text})", number(most)))
            }
            _ => self.filled(spot, layout, text),
        }
    }

    /// Takes the free space, when the layout asks for it and there is an end
    /// to it.
    fn filled(&self, spot: &Spot<'a>, layout: &Layout, text: String) -> String {
        let (wide, high) = (layout.width == Size::Fill, layout.height == Size::Fill);
        match spot.flow {
            Flow::Row if wide && spot.wide => format!("fill({text})"),
            Flow::Row if high => format!("stretch({text})"),
            Flow::Column if high && spot.high => format!("fill({text})"),
            Flow::Column if wide && !spot.stretched => format!("stretch({text})"),
            _ => text,
        }
    }

    /// A component as an expression. A long one, or one that needs more than
    /// an expression, becomes a function.
    fn inlined(&self, spot: &Spot<'a>, at: usize, part: Part) -> String {
        let node = &self.page.nodes[at];
        if !part.named && part.lets.is_empty() && part.view.len() < LONG {
            return part.view;
        }
        let end = if part.view.starts_with("picture(") || part.view.contains(".trigger_with(") {
            ""
        } else {
            ".into()"
        };
        let mut body: String = part.lets.concat();
        body.push_str(&format!("{}{end}", part.view));
        let params = self.row_params(&spot.env);
        let params: Vec<(&str, String)> = params
            .iter()
            .map(|(name, ty)| (name.as_str(), ty.clone()))
            .collect();
        let function = self.function(Function {
            doc: String::new(),
            start: "fn",
            name: node.ident.clone(),
            params: &params,
            result: " -> View".into(),
            body,
        });
        let arguments = self.arguments_of(&spot.env, &function);
        self.add(Section::Views, function);
        format!("{}({arguments})", node.ident)
    }

    // Components

    fn component(&self, spot: &Spot<'a>, at: usize) -> Part {
        let node = self.page.nodes[at].node;
        let env = &spot.env;
        let layout = &node.layout;
        let text = |key: &str| self.text(env, at, key);
        let when_off = |view: &mut String| {
            if let Some(enabled) = self.enabled(spot, at) {
                view.push_str(&format!(".disabled({})", negated(&enabled)));
            }
        };
        let click = || self.event(env, at, "click", "", "");
        match node.kind.as_str() {
            "row" => Part::new(self.container(spot, at, layout, Flow::Row)),
            "column" => Part::new(self.container(spot, at, layout, Flow::Column)),
            "grid" => Part::new(self.grid(spot, at)),
            "card" => {
                let inner = Layout {
                    background: None,
                    radius: None,
                    ..layout.clone()
                };
                let mut content = self.container(spot, at, &inner, Flow::Column);
                if let Some(title) = self.some_text(env, at, "title") {
                    let mut header = format!("card_header({title}).flush()");
                    if let Some(subtitle) = self.some_text(env, at, "subtitle") {
                        header.push_str(&format!(".subtitle({subtitle})"));
                    }
                    let first = content.find(".child").unwrap_or(content.len());
                    content.insert_str(first, &format!(".child({header})"));
                }
                let mut view = format!(
                    "card([{content}{}]).padding(SpaceToken::None)",
                    look(layout)
                );
                if let Some(click) = click() {
                    view.push_str(&format!(".on_press({click})"));
                    let label = self.title(at);
                    view.push_str(&format!(".label({})", quoted(&label)));
                    when_off(&mut view);
                }
                Part::new(view)
            }
            "split" => self.split(spot, at),
            "tabs" => self.tabs(spot, at),
            "scroll" => {
                let direction = self.fixed_choice(at, "direction");
                let horizontal = direction == "horizontal";
                let inner = Spot {
                    high: false,
                    wide: !horizontal,
                    ..spot.clone()
                };
                let flow = if horizontal { Flow::Row } else { Flow::Column };
                let content = self.container(&inner, at, layout, flow);
                let mut view = format!("scroll_view({content})");
                if horizontal {
                    view.push_str(".horizontal()");
                }
                if direction == "both" {
                    view = format!("scroll_view(scroll_view({content}).horizontal())");
                }
                Part::new(view)
            }
            "divider" => Part::new(match self.fixed_choice(at, "direction").as_str() {
                "vertical" => "divider().vertical()",
                _ => "divider()",
            }),
            "heading" | "text" => {
                let mut view = format!("text({})", text("text"));
                let align = self.choice(env, at, "text_align", |side| {
                    format!("TextAlign::{}", pascal_of(side))
                });
                if align != "TextAlign::Start" {
                    view.push_str(&format!(".style(aligned({align}))"));
                }
                let size = if node.kind == "heading" {
                    "level"
                } else {
                    "size"
                };
                let font = self.choice(env, at, size, |size| {
                    format!("FontToken::{}", pascal_of(size))
                });
                view.push_str(&format!(".font({font})"));
                if node.kind == "text" {
                    let weight = self.choice(env, at, "weight", |weight| {
                        format!("FontWeight::{}", weight.to_uppercase())
                    });
                    view.push_str(match weight.as_str() {
                        "FontWeight::REGULAR" => "",
                        "FontWeight::MEDIUM" => ".font_medium()",
                        "FontWeight::SEMIBOLD" => ".font_semibold()",
                        "FontWeight::BOLD" => ".font_bold()",
                        _ => "",
                    });
                    if weight.starts_with("match") {
                        view.push_str(&format!(".weight({weight})"));
                    }
                    if node.prop("max_lines") != Value::Number(0.0) {
                        let lines = self.whole(env, at, "max_lines");
                        view.push_str(&format!(".max_lines({lines})"));
                    }
                }
                view.push_str(&match self.color(env, at, "color") {
                    Paint::Token(token) => format!(".text_color(ColorToken::{token})"),
                    Paint::Raw(color) => format!(".text_color_raw({color})"),
                });
                Part::new(self.with_look(at, view))
            }
            "badge" => {
                let mut view = format!("badge({})", text("text"));
                let tone = self.choice(env, at, "tone", |tone| {
                    format!("BadgeTone::{}", pascal_of(tone))
                });
                if tone != "BadgeTone::Neutral" {
                    view.push_str(&format!(".tone({tone})"));
                }
                let variant = self.choice(env, at, "variant", |variant| {
                    format!("BadgeVariant::{}", pascal_of(variant))
                });
                match variant.as_str() {
                    "BadgeVariant::Soft" => {}
                    "BadgeVariant::Solid" => view.push_str(".solid()"),
                    "BadgeVariant::Outline" => view.push_str(".outline()"),
                    _ => view.push_str(&format!(".variant({variant})")),
                }
                Part::new(view)
            }
            "link" => {
                let mut view = format!("button({}).variant(ButtonVariant::Link)", text("text"));
                let url = self.prop(env, at, "url");
                let open = if url.constant_text() == Some("") {
                    String::new()
                } else {
                    let url = self.text(env, at, "url");
                    let url = if url.starts_with('"') {
                        url
                    } else {
                        format!("&{url}")
                    };
                    format!("app.ui.follow_link({url});")
                };
                if let Some(click) = self.event(env, at, "click", "", &open) {
                    view.push_str(&format!(".on_press({click})"));
                }
                when_off(&mut view);
                Part::new(view)
            }
            "button" => {
                let mut view = format!("button({})", text("label"));
                if let Some(icon) = self.icon(env, at) {
                    add_icon(&mut view, &icon);
                }
                self.button_look(env, at, &mut view, "Primary");
                match self.fixed_or(env, at, "size").as_str() {
                    "sm" => view.push_str(".size(ControlToken::Sm)"),
                    "lg" => view.push_str(".size(ControlToken::Lg)"),
                    "md" => {}
                    _ => {
                        let size = self.choice(env, at, "size", |size| {
                            format!("ControlToken::{}", pascal_of(size))
                        });
                        view.push_str(&format!(".size({size})"));
                    }
                }
                if self.constant_truth(at, "busy") != Some(false) {
                    view.push_str(&format!(".loading({})", self.truth(env, at, "busy")));
                }
                when_off(&mut view);
                if let Some(click) = click() {
                    view.push_str(&format!(".on_press({click})"));
                }
                Part::new(view)
            }
            "icon_button" => {
                let icon = self.icon(env, at).unwrap_or_else(|| icon_name("plus"));
                // It has to have one.
                let icon = match icon.starts_with(ICON_BY_NAME) {
                    true => format!("{icon}.unwrap_or(IconName::Plus)"),
                    false => icon,
                };
                let mut view = format!("icon_button({icon}, {})", text("label"));
                self.button_look(env, at, &mut view, "Ghost");
                match self.fixed_or(env, at, "size").as_str() {
                    "sm" => view.push_str(".sm()"),
                    "lg" => view.push_str(".lg()"),
                    "md" => {}
                    _ => {
                        let size = self.choice(env, at, "size", |size| {
                            match size {
                                "sm" => "SpaceToken::S4",
                                "lg" => "SpaceToken::S6",
                                _ => "SpaceToken::S5",
                            }
                            .into()
                        });
                        view.push_str(&format!(".size({size})"));
                    }
                }
                when_off(&mut view);
                if let Some(click) = click() {
                    view.push_str(&format!(".on_press({click})"));
                }
                Part::new(view)
            }
            "text_field" | "text_area" | "number_field" | "checkbox" | "switch" | "radio"
            | "select" | "combo_box" | "slider" | "date_picker" | "file_picker" => {
                self.input(spot, at)
            }
            "table" => self.table(spot, at),
            "list" => self.list(spot, at),
            "line_chart" | "bar_chart" | "pie_chart" => self.chart(spot, at),
            "gauge" => {
                let (value, min, max) = (
                    self.float(env, at, "value", "f64"),
                    self.float(env, at, "min", "f64"),
                    self.float(env, at, "max", "f64"),
                );
                let mut view = format!("gauge_chart({value}).range({min}, {max})");
                if let Some(label) = self.some_text(env, at, "label") {
                    view.push_str(&format!(".title({label})"));
                }
                view.push_str(&self.chart_format(env, at));
                Part::new(view)
            }
            "stat" => {
                let value = self.prop(env, at, "value");
                let style = self.prop(env, at, "format");
                let shown = if style.constant_text() == Some("") && !value.fails {
                    value.to_into()
                } else if value.fails {
                    let text = value.value();
                    let value = self.settled(
                        env,
                        at,
                        "value",
                        Code {
                            ty: Ty::Val,
                            ..value
                        },
                        text,
                    );
                    format!("shown({value}, {})", style.str())
                } else {
                    format!("shown({}, {})", value.arg(), style.str())
                };
                let mut view = format!("stat({}, {shown})", text("label"));
                let trend = self.choice(env, at, "trend", |trend| match trend {
                    "none" => "Trend::Flat".into(),
                    trend => format!("Trend::{}", pascal_of(trend)),
                });
                if let Some(change) = self.some_text(env, at, "change") {
                    view.push_str(&format!(".change({trend}, {change})"));
                }
                if let Some(icon) = self.icon(env, at) {
                    add_icon(&mut view, &icon);
                }
                Part::new(view)
            }
            "progress" => {
                let empty = node.prop("value") == Value::Empty;
                let mut view = if empty {
                    "progress_bar(0.0).indeterminate()".to_string()
                } else {
                    let value = self.float(env, at, "value", "f64");
                    let value = match value.parse::<f64>() {
                        Ok(value) => number(value / 100.0),
                        Err(_) => format!("({value} / 100.0) as f32"),
                    };
                    format!("progress_bar({value})")
                };
                let label = self.some_text(env, at, "label");
                if let Some(label) = &label {
                    view.push_str(&format!(".label({label})"));
                }
                Part::new(match label {
                    Some(label) => format!("labelled({label}, false, {view})"),
                    None => view,
                })
            }
            "spinner" => {
                let size = self.choice(env, at, "size", |size| {
                    match size {
                        "sm" => "SpaceToken::S4",
                        "lg" => "SpaceToken::S10",
                        _ => "SpaceToken::S6",
                    }
                    .into()
                });
                Part::new(format!(
                    "progress_circle(0.0).indeterminate().diameter({size}).label({})",
                    text("label")
                ))
            }
            "alert" => {
                let mut view = format!("banner({})", text("title"));
                if let Some(message) = self.some_text(env, at, "text") {
                    view.push_str(&format!(".message({message})"));
                }
                let tone = self.choice(env, at, "tone", |tone| {
                    format!("ToastTone::{}", pascal_of(tone))
                });
                Part::new(format!("{view}.tone({tone})"))
            }
            "menu_button" => self.menu(spot, at),
            "breadcrumb" => {
                let options = self.options(env, at, "items");
                let state = env.state(self.page, at);
                let select = self.event(env, at, "select", "name", "chosen.set(name);");
                let mut part = Part::new(String::new());
                part.lets.push(format!("let names = texts({options});\n"));
                part.lets.push(format!("let chosen = {state};\n"));
                part.view = format!(
                    "breadcrumb(names.iter().map(crumb).collect::<Vec<_>>())\
                     .on_select(with_name(names, {}))",
                    select.unwrap_or_default()
                );
                part.named()
            }
            "pagination" => {
                let value = self.value_of(env, at);
                let pages = self.whole(env, at, "pages");
                let mut part = Part::new(String::new());
                part.lets
                    .push(format!("let part = {};\n", env.state(self.page, at)));
                let change = self.event(env, at, "change", "number", "part.set(number);");
                part.view = format!(
                    "pagination({value}, {pages}).on_change({})",
                    change.unwrap_or_default()
                );
                part.named()
            }
            "image" => {
                let fit = self.choice(env, at, "fit", |fit| {
                    format!("ImageFit::{}", pascal_of(fit))
                });
                let path = self.prop(env, at, "image");
                let path = if path == Code::empty() {
                    "\"\"".into()
                } else {
                    let text = self.text(env, at, "image");
                    if text.starts_with('"') {
                        text
                    } else {
                        format!("&{text}")
                    }
                };
                let label = text("description");
                let label = if label.starts_with('"') {
                    label
                } else {
                    format!("&{label}")
                };
                Part::new(self.with_look(at, format!("picture({path}, {label}, {fit})")))
            }
            "icon" => {
                let Some(icon) = self.icon(env, at) else {
                    return Part::new("div()");
                };
                let by_name = icon.starts_with(ICON_BY_NAME);
                let named = if by_name { "name" } else { &icon };
                let size = self.float(env, at, "size", "f32");
                let mut view = format!("icon({named}).size_raw({size})");
                view.push_str(&match self.color(env, at, "color") {
                    Paint::Token(token) => format!(".color(ColorToken::{token})"),
                    Paint::Raw(color) => format!(".color_raw({color})"),
                });
                view.push_str(&match self.some_text(env, at, "label") {
                    Some(label) => format!(".label({label})"),
                    None => ".decorative()".into(),
                });
                if by_name {
                    view = format!("div().children({icon}.map(|name| {view}))");
                }
                Part::new(view)
            }
            kind => {
                let what = format!("The export does not know the component “{kind}”.");
                let note = self.report(Some(at), &what);
                let mut part =
                    Part::new(format!("nothing_here({}.into())", quoted(&self.title(at))));
                part.lets.push(note);
                part.named()
            }
        }
    }

    /// Background and corners for something that has none of its own.
    fn with_look(&self, at: usize, view: String) -> String {
        let layout = &self.page.nodes[at].node.layout;
        let look = format!("{}{}", padding(&layout.padding), look(layout));
        if look.is_empty() {
            view
        } else {
            // The box gives all of its height to what needs one.
            match needs_height(&self.page.nodes[at].node.kind) {
                true => format!("div(){look}.child(fill({view}))"),
                false => format!("div(){look}.child({view})"),
            }
        }
    }

    fn button_look(&self, env: &Env<'a>, at: usize, view: &mut String, usual: &str) {
        let variant = self.choice(env, at, "variant", |variant| {
            format!("ButtonVariant::{}", pascal_of(variant))
        });
        if variant != format!("ButtonVariant::{usual}") {
            view.push_str(&format!(".variant({variant})"));
        }
    }

    /// A choice that decides about the structure, so it has to be fixed.
    fn fixed_choice(&self, at: usize, key: &str) -> String {
        let node = &self.page.nodes[at];
        let default = || {
            let spec = node.spec.and_then(|spec| spec.prop(key));
            spec.map(|spec| spec.default.to_text()).unwrap_or_default()
        };
        match node.node.prop(key) {
            Value::Formula(_) => {
                let title = node
                    .spec
                    .and_then(|spec| spec.prop(key))
                    .map_or(key, |spec| spec.title);
                self.report(
                    Some(at),
                    &format!("“{title}” is a formula. The export uses “{}”.", default()),
                );
                default()
            }
            value => value.to_text(),
        }
    }

    /// The choice, or `formula`.
    fn fixed_or(&self, _env: &Env<'a>, at: usize, key: &str) -> String {
        match self.page.nodes[at].node.prop(key) {
            Value::Formula(_) => "formula".into(),
            value => value.to_text(),
        }
    }

    fn whole(&self, env: &Env<'a>, at: usize, key: &str) -> String {
        let code = self.prop(env, at, key);
        match code.constant {
            Some(crate::code::Constant::Number(value)) => format!("{}", value.max(0.0) as usize),
            _ if code.ty == Ty::Count && !code.fails => code.text,
            _ => {
                let text = self.float(env, at, key, "f64");
                match is_one_call(&text) {
                    true => format!("{text} as usize"),
                    false => format!("({text}) as usize"),
                }
            }
        }
    }

    fn enabled(&self, spot: &Spot<'a>, at: usize) -> Option<String> {
        let own = self.page.nodes[at].node.enabled_when.as_ref();
        let own = own.map(|when| self.condition(&spot.env, at, "enabled", when));
        match (&spot.enabled, own) {
            (outer, Some(own)) => Some(both(outer.as_deref(), &own)),
            (outer, None) => outer.clone(),
        }
    }

    fn grid(&self, spot: &Spot<'a>, at: usize) -> String {
        let layout = &self.page.nodes[at].node.layout;
        let env = &spot.env;
        let columns = self.whole(env, at, "columns");
        let narrowest = self.float(env, at, "min_column_width", "f32");
        let inner = Spot {
            flow: Flow::Cell,
            wide: true,
            high: false,
            stretched: true,
            ..spot.clone()
        };
        let inner = Spot {
            enabled: self.enabled(spot, at),
            ..inner
        };
        let mut view = format!("tiles({columns}, {narrowest}, {})", number(layout.gap));
        let children =
            (0..self.page.nodes.len()).filter(|n| self.page.nodes[*n].parent == Some(at));
        for child in children {
            self.add_child(&mut view, &inner, child);
        }
        let style = format!("{}{}", padding(&layout.padding), look(layout));
        if style.is_empty() {
            view
        } else {
            format!("div(){style}.child({view})")
        }
    }

    fn split(&self, spot: &Spot<'a>, at: usize) -> Part {
        let node = &self.page.nodes[at];
        let vertical = self.fixed_choice(at, "direction") == "vertical";
        let inner = Spot {
            flow: Flow::Cell,
            wide: true,
            high: true,
            enabled: self.enabled(spot, at),
            ..spot.clone()
        };
        let sides: Vec<String> = (0..self.page.nodes.len())
            .filter(|child| self.page.nodes[*child].parent == Some(at))
            .map(|child| {
                let view = self.placed(&inner, child);
                match &self.page.nodes[child].node.visible_when {
                    None => view,
                    Some(when) => {
                        let when = self.condition(&spot.env, child, "visible", when);
                        match is_one_call(&when) {
                            true => format!("div().children({when}.then(|| {view}))"),
                            false => format!("div().children(({when}).then(|| {view}))"),
                        }
                    }
                }
            })
            .collect();
        let side = |at: usize| sides.get(at).cloned().unwrap_or_else(|| "div()".into());
        let direction = if vertical { ".vertical()" } else { "" };
        let fraction = self.float(&spot.env, at, "fraction", "f32");
        let view = format!(
            "split_view({}, {}){direction}.fraction({fraction}).label({})",
            side(0),
            side(1),
            quoted(&node.node.name)
        );
        Part::new(self.with_look(at, view))
    }

    fn tabs(&self, spot: &Spot<'a>, at: usize) -> Part {
        let env = &spot.env;
        let children: Vec<usize> = (0..self.page.nodes.len())
            .filter(|child| self.page.nodes[*child].parent == Some(at))
            .collect();
        let state = env.state(self.page, at);
        let mut part = Part::new(String::new()).named();
        part.lets
            .push(format!("let open = {};\n", self.value_of(env, at)));
        let change = format!("{state}.set(index + 1);");
        let change = self
            .event(env, at, "change", "index", &change)
            .unwrap_or_default();
        let titles: Vec<String> = children
            .iter()
            .map(|child| format!("tab({})", self.text(env, *child, "title")))
            .collect();
        let look = self.choice(env, at, "variant", |variant| {
            format!("TabsVariant::{}", pascal_of(variant))
        });
        let inner = Spot {
            flow: Flow::Column,
            stretched: true,
            enabled: self.enabled(spot, at),
            ..spot.clone()
        };
        let mut arms = String::new();
        for (index, child) in children.iter().enumerate() {
            let layout = &self.page.nodes[*child].node.layout;
            let content = self.container(&inner, *child, layout, Flow::Column);
            let content = self.inlined(&inner, *child, Part::new(content));
            let pattern = if index + 1 == children.len() {
                "_".to_string()
            } else {
                (index + 1).to_string()
            };
            arms.push_str(&format!("{pattern} => View::from({content}),\n"));
        }
        if children.is_empty() {
            arms.push_str("_ => div().into(),\n");
        }
        if children.len() == 1 {
            part.lets.push(format!(
                "let content = {};\n",
                arms.trim_start_matches("_ => ")
                    .trim_end()
                    .trim_end_matches(',')
            ));
        } else {
            part.lets
                .push(format!("let content = match open {{\n{arms}}};\n"));
        }
        let content = if spot.high {
            "fill(content)"
        } else {
            "content"
        };
        part.view = format!(
            "div().gap_3().child(tabs([{}]).variant({look}).selected(open.saturating_sub(1))\
             .on_select({change})).child({content})",
            titles.join(", ")
        );
        part
    }

    fn menu(&self, spot: &Spot<'a>, at: usize) -> Part {
        let env = &spot.env;
        let node = &self.page.nodes[at];
        let options = self.options(env, at, "items");
        let state = env.state(self.page, at);
        let select = self.event(env, at, "select", "name", "chosen.set(name.to_string());");
        let mut body = format!("let chosen = {state};\n");
        let mut view = format!(
            "menu(texts({options}).iter().map(|name| menu_item(name, name)).collect::<Vec<_>>())\
             .key({}).bind(chosen.popup).on_activate({})",
            self.key(env, at),
            select.unwrap_or_default()
        );
        if let Some(enabled) = self.enabled(spot, at) {
            view.push_str(&format!(".disabled({})", negated(&enabled)));
        }
        body.push_str(&view);
        let name = self.popup(env, at, "menu", "Menu", body);
        let overlays = format!("{name}.overlays()");
        self.raise(at, overlays);
        let label = self.text(env, at, "label");
        let icon = self.icon(env, at);
        let mut button = format!("button({label})");
        if let Some(icon) = icon {
            add_icon(&mut button, &icon);
        }
        self.button_look(env, at, &mut button, "Primary");
        let _ = node;
        Part::new(format!("{name}.trigger_with({button})")).named()
    }

    /// The function that builds something with a list or calendar that opens
    /// above the page. Gives the call.
    fn popup(&self, env: &Env<'a>, at: usize, end: &str, ty: &str, body: String) -> String {
        let name = self.free(&format!("{}_{end}", self.page.nodes[at].ident));
        let params = self.row_params(env);
        let params: Vec<(&str, String)> = params
            .iter()
            .map(|(name, ty)| (name.as_str(), ty.clone()))
            .collect();
        let function = self.function(Function {
            doc: String::new(),
            start: "fn",
            name: name.clone(),
            params: &params,
            result: format!(" -> {ty}"),
            body,
        });
        let arguments = self.arguments_of(env, &function);
        self.add(Section::Views, function);
        format!("{name}({arguments})")
    }

    /// Puts something above the page: `overlays` is a list with one in it, or
    /// something to go through. In a list every row has its own, and only the
    /// one that is open is built.
    fn raise(&self, at: usize, overlays: String) {
        let node = &self.page.nodes[at];
        let push = |overlays: &str| match in_brackets(overlays) {
            Some(one) => format!("overlays.push({one});\n"),
            None => format!("overlays.extend({overlays});\n"),
        };
        if node.lists.is_empty() {
            self.overlays.borrow_mut().push(overlays);
            return;
        }
        let own = overlays
            .replace(", place)", ", &place)")
            .replace("(place)", "(&place)");
        let state = format!("app.pages.{}.{}.of(&place)", self.page.ident, node.ident);
        let mut body = format!("if {state}.popup.get().open {{\n{}}}\n", push(&own));
        for (level, list) in node.lists.iter().enumerate().rev() {
            let types = self.row_types.borrow();
            let ty = types.iter().find(|(at, _)| at == list).map(|(_, ty)| ty);
            let outer = if level == 0 { "" } else { "place" };
            let place = self.row_place(ty, outer);
            let given = if level == 0 {
                "app"
            } else {
                "app, item, &place"
            };
            let rows = format!("{}_rows({given})", self.page.nodes[*list].ident);
            let item = if uses(&body, "item") || uses(&place, "item") {
                "item"
            } else {
                "_"
            };
            let head = match uses(&place, "index") {
                true => format!("for (index, {item}) in {rows}.iter().enumerate()"),
                false => format!("for {item} in {rows}.iter()")
                    .replace(".iter()", "")
                    .replace(" in ", " in &"),
            };
            body = format!("{head} {{\nlet place = {place};\n{body}}}\n");
        }
        self.overlays.borrow_mut().push(body);
    }

    /// The text that tells the rows of a list apart.
    fn row_place(&self, ty: Option<&Ty>, outer: &str) -> String {
        let key = match ty {
            Some(Ty::Row(source)) => {
                let key = self.plan.sources[*source].key();
                let code = Code::place(format!("item.{}", key.ident), key.ty);
                code.string()
            }
            _ => "index.to_string()".into(),
        };
        if outer.is_empty() {
            key
        } else {
            format!("format!(\"{{}}/{{}}\", {outer}, {key})")
        }
    }

    /// A key that no other component has.
    fn key(&self, _env: &Env<'a>, at: usize) -> String {
        let node = &self.page.nodes[at];
        let key = format!("{}-{}", self.page.ident, node.ident).replace('_', "-");
        if node.lists.is_empty() {
            quoted(&key)
        } else {
            format!("format!(\"{key}-{{place}}\")")
        }
    }

    fn dialog(&self, env: &Env<'a>, at: usize) {
        let node = self.page.nodes[at].node;
        let spot = Spot {
            env: env.clone(),
            flow: Flow::Column,
            wide: true,
            high: false,
            enabled: None,
            stretched: true,
        };
        let layout = Layout {
            background: None,
            radius: None,
            ..node.layout.clone()
        };
        // Lists and calendars of the inputs lie above the dialog.
        let place = self.overlays.borrow().len();
        let content = self.container(&spot, at, &layout, Flow::Column);
        let state = env.state(self.page, at);
        let width = self.choice(env, at, "size", |size| {
            match size {
                "sm" => "360.0",
                "lg" => "720.0",
                _ => "520.0",
            }
            .into()
        });
        let title = self.text(env, at, "title");
        let mut view = format!(
            "dialog({title}).key({}).open({}).width({width}).content({content})",
            self.key(env, at),
            self.value_of(env, at),
        );
        if let Some(message) = self.some_text(env, at, "description") {
            view.push_str(&format!(".message({message})"));
        }
        let close = self.event(env, at, "close", "", &format!("{state}.set(false);"));
        match self.constant_truth(at, "dismissible") {
            Some(true) => view.push_str(".dismiss(Dismiss::ALL)"),
            Some(false) => view.push_str(".dismiss(Dismiss::NONE)"),
            None => view.push_str(&format!(
                ".dismiss(if {} {{ Dismiss::ALL }} else {{ Dismiss::NONE }})",
                self.truth(env, at, "dismissible")
            )),
        }
        view.push_str(&format!(
            ".on_dismiss({}).into()",
            close.unwrap_or_default()
        ));
        let name = self.page.nodes[at].ident.clone();
        let function = self.function(Function {
            doc: String::new(),
            start: "fn",
            name: name.clone(),
            params: &[],
            result: " -> OverlayBuilder".into(),
            body: view,
        });
        self.add(Section::Views, function);
        self.overlays
            .borrow_mut()
            .insert(place, format!("[{name}(app)]"));
    }

    // Data

    /// The rows a table or list shows, as a function `<name>_rows`. Gives the
    /// type of a row.
    fn rows(&self, env: &Env<'a>, at: usize) -> Ty {
        let node = &self.page.nodes[at];
        let named = env.source_of(node.node);
        // What uses the row of the table itself, not the one around it.
        let mut own = String::new();
        let (rows, ty) = match named {
            Some(source) => (
                format!("app.data.{}.rows()", self.plan.sources[source].ident),
                Ty::Row(source),
            ),
            None => {
                let code = self.prop(env, at, "source");
                match code.ty {
                    Ty::Rows(source) => (code.text, Ty::Row(source)),
                    _ => {
                        if let Value::Text(name) = node.node.prop("source") {
                            let what = format!("There is no data source “{name}”.");
                            self.report(Some(at), &what);
                        }
                        let text = match code.constant {
                            _ if written_list(&code).is_some() => {
                                written_list(&code).unwrap_or_default().to_string()
                            }
                            Some(_) => "Vec::<Value>::new()".into(),
                            None => {
                                let fails = Code {
                                    ty: Ty::Val,
                                    fails: true,
                                    ..code.clone()
                                };
                                let text = format!("Value::List(formula::items({})?)", code.arg());
                                let text = self.settled(env, at, "source", fails, text);
                                format!("formula::items({text}).unwrap_or_default()")
                            }
                        };
                        (text, Ty::Val)
                    }
                }
            }
        };
        let item = Code {
            form: Form::Ref,
            ..Code::new("item", ty.clone())
        };
        let search = self.prop(env, at, "search");
        let searching =
            !matches!(node.node.prop("search"), Value::Empty) && search.constant_text() != Some("");
        let filter = node.node.prop("filter");
        let sort = self.prop(env, at, "sort_by");
        let sorting = !matches!(sort.constant_text(), Some("")) && sort != Code::empty();
        let body = if !searching && filter == Value::Empty && !sorting {
            match ty {
                Ty::Row(_) => format!("{rows}.to_vec()"),
                _ => rows,
            }
        } else {
            let search = if searching {
                let text = search.string();
                let text = self.settled(
                    env,
                    at,
                    "search",
                    Code {
                        ty: Ty::Str,
                        ..search.clone()
                    },
                    text,
                );
                format!("&{text}")
            } else {
                "\"\"".into()
            };
            let fits = if filter == Value::Empty {
                "|_| true".to_string()
            } else {
                let env = env.with_item(item.clone());
                let code = self
                    .known(Some(at), "filter", env.value(&filter, false))
                    .truth();
                let text = code.text.clone();
                let text = self.settled(&env, at, "filter", code, text);
                format!("|item| {text}")
            };
            let sort_text = if sorting {
                let text = sort.str();
                if sort.fails {
                    let text = self.settled(
                        env,
                        at,
                        "sort_by",
                        Code {
                            ty: Ty::Str,
                            ..sort.clone()
                        },
                        sort.string(),
                    );
                    format!("&{text}")
                } else {
                    text
                }
            } else {
                "\"\"".into()
            };
            let descending = self.truth(env, at, "descending");
            own.clone_from(&fits);
            let rows = rows.strip_prefix("vec!").unwrap_or(&rows);
            format!("pick(&{rows}, {search}, {fits}, {sort_text}, {descending})")
        };
        let params = self.row_params(env);
        let params: Vec<(&str, String)> = params
            .iter()
            .map(|(name, ty)| (name.as_str(), ty.clone()))
            .collect();
        // The arguments are the ones other formulas use for `<name>.count`.
        let mut all = vec!["app: App".to_string()];
        if !node.lists.is_empty() {
            all.extend(params.iter().map(|(name, ty)| {
                let used =
                    uses(&body, name) && (*name != "item" || uses(&body.replace(&own, ""), name));
                format!("{}{name}: {ty}", if used { "" } else { "_" })
            }));
        }
        let app = if uses(&body, "app") { "" } else { "_" };
        self.add(
            Section::Values,
            format!(
                "\n{}fn {}_rows({app}{}) -> Vec<{}> {{\n{body}\n}}\n",
                comment("///", &format!("The rows “{}” shows.", node.node.name)),
                node.ident,
                all.join(", "),
                self.row_type(&ty)
            ),
        );
        ty
    }

    /// `rows`, and what to say when there are none.
    fn empty_text(&self, env: &Env<'a>, at: usize) -> String {
        let text = self.text(env, at, "empty_text");
        match env.source_of(self.page.nodes[at].node) {
            Some(source) => {
                let text = if text.starts_with('"') {
                    text
                } else {
                    format!("&{text}")
                };
                format!("app.data.{}.note({text})", self.plan.sources[source].ident)
            }
            None => text,
        }
    }

    /// What clicking a row does besides the actions.
    fn choose_row(&self, env: &Env<'a>, at: usize) -> String {
        let node = &self.page.nodes[at];
        match env.source_of(node.node) {
            Some(source) => format!(
                "app.data.{}.select(Some(row.clone()));",
                self.plan.sources[source].ident
            ),
            None if node.node.kind == "table" => "table.choose(Fields::write(&row));".into(),
            None => "chosen.set(Fields::write(&row));".into(),
        }
    }

    fn table(&self, spot: &Spot<'a>, at: usize) -> Part {
        let env = &spot.env;
        let node = &self.page.nodes[at];
        let ty = self.rows(env, at);
        let row = self.row_type(&ty);
        let columns = node.node.prop("columns");
        if let Value::Formula(_) = columns {
            self.report(
                Some(at),
                "The columns are a formula. The export shows every field.",
            );
        }
        let mut columns = Column::list_from(&columns);
        if columns.is_empty() {
            if let Ty::Row(source) = &ty {
                let fields = self.plan.sources[*source].source.known_fields();
                let titles = &self.plan.sources[*source].source.fields;
                columns = fields
                    .iter()
                    .map(|name| {
                        let title = titles.iter().find(|field| field.name == *name);
                        let title = title
                            .map(|field| field.title.clone())
                            .filter(|t| !t.is_empty());
                        Column::new(name, title.unwrap_or_else(|| name.clone()))
                    })
                    .collect();
            }
        }
        let inner = env.with_item(Code {
            form: Form::Ref,
            ..Code::new("row", ty.clone())
        });
        let mut texts = Vec::new();
        for (index, column) in columns.iter().enumerate() {
            let value = match &column.value {
                Some(formula) => {
                    self.known(Some(at), &column.title, inner.formula(formula.source()))
                }
                None => self.known(
                    Some(at),
                    &column.title,
                    inner
                        .expr(&item_field(&column.field))
                        .or_else(|_| Ok::<_, String>(Code::empty())),
                ),
            };
            let what = format!("column_{}", index + 1);
            let value = if value.fails {
                let text = value.value();
                let text = self.settled(
                    &inner,
                    at,
                    &what,
                    Code {
                        ty: Ty::Val,
                        ..value
                    },
                    text,
                );
                Code::new(text, Ty::Val)
            } else {
                value
            };
            let closure = format!("|row: &{row}|");
            let shown = match value.form {
                Form::Place if !value.ty.is_copy() => format!("{}.clone()", value.atom()),
                _ => value.arg(),
            };
            let closure = if uses(&shown, "row") {
                closure
            } else {
                closure.replace("|row", "|_")
            };
            let starts = if uses(&shown, "app") || uses(&shown, "place") {
                "move "
            } else {
                ""
            };
            let mut value = format!("{starts}{closure} {shown}");
            if uses(&shown, "place") {
                value = value
                    .replace(", place)", ", &place)")
                    .replace("(place)", "(&place)");
                value = format!("{{\nlet place = place.to_string();\n{value}\n}}");
            }
            let mut text = format!("data_column({}, {value})", quoted(&column.title));
            if let Some(width) = column.width {
                text.push_str(&format!(".width({})", number(width)));
            }
            text.push_str(match column.align {
                ColumnAlign::Start => "",
                ColumnAlign::Center => ".centered()",
                ColumnAlign::End => ".at_end()",
            });
            if column.badge {
                text.push_str(".as_badge()");
            }
            if !column.format.is_empty() {
                text.push_str(&format!(".format({})", quoted(&column.format)));
            }
            texts.push(text);
        }
        let mut part = Part::new(String::new()).named();
        part.lets
            .push(format!("let table = {};\n", env.state(self.page, at)));
        let columns = if columns.is_empty() && ty == Ty::Val {
            part.lets.push(format!(
                "let rows = {}_rows({});\n",
                node.ident,
                env.arguments(self.page, at).join(", ")
            ));
            part.lets
                .push("let columns = every_column(&rows);\n".into());
            "rows, columns".to_string()
        } else {
            part.lets
                .push(format!("let columns = vec![{}];\n", texts.join(", ")));
            format!(
                "{}_rows({}), columns",
                node.ident,
                env.arguments(self.page, at).join(", ")
            )
        };
        let mut view = format!("data_table(table, {columns})");
        if node.node.prop("page_size") != Value::Number(0.0) {
            view.push_str(&format!(
                ".in_parts_of({})",
                self.whole(env, at, "page_size")
            ));
        }
        view.push_str(&format!(".empty({})", self.empty_text(env, at)));
        let choose = self.choose_row(env, at);
        let inner = env.with_item(Code::place("row", ty));
        if let Some(select) = self.event(&inner, at, "select", &format!("row: {row}"), &choose) {
            view.push_str(&format!(".on_select({select})"));
        }
        if node
            .node
            .events
            .get("open")
            .is_some_and(|actions| !actions.is_empty())
        {
            let choose = self.choose_row(env, at);
            if let Some(open) = self.event(&inner, at, "open", &format!("row: {row}"), &choose) {
                view.push_str(&format!(".on_open({open})"));
            }
        }
        if let Some(source) = env.source_of(node.node) {
            let ident = &self.plan.sources[source].ident;
            view.push_str(&format!(
                ".marked(move |row| app.data.{ident}.is_selected(row))"
            ));
        }
        part.view = view;
        part
    }

    fn list(&self, spot: &Spot<'a>, at: usize) -> Part {
        let env = &spot.env;
        let node = &self.page.nodes[at];
        let ty = self.rows(env, at);
        self.row_types.borrow_mut().push((at, ty.clone()));
        let row = self.row_type(&ty);
        let mut inner = env.with_item(Code {
            form: Form::Ref,
            ..Code::new("item", ty.clone())
        });
        inner.lists.push(at);
        let inside = Spot {
            env: inner.clone(),
            flow: Flow::Column,
            wide: true,
            high: false,
            enabled: spot.enabled.clone(),
            stretched: true,
        };
        let layout = Layout {
            padding: Edges::default(),
            background: None,
            radius: None,
            ..node.node.layout.clone()
        };
        let content = self.container(&inside, at, &layout, Flow::Column);
        // A single child needs no box around it.
        let content = single_child(&content).unwrap_or(content);
        let name = self.free(&format!("{}_row", node.ident));
        let params = self.row_params(&inner);
        let params: Vec<(&str, String)> = params
            .iter()
            .map(|(name, ty)| (name.as_str(), ty.clone()))
            .collect();
        let function = self.function(Function {
            doc: String::new(),
            start: "fn",
            name: name.clone(),
            params: &params,
            result: " -> View".into(),
            body: format!("{content}.into()"),
        });
        let parameters = head(&function).to_string();
        self.add(Section::Views, function);
        let mut arguments = Vec::new();
        if parameters.contains("app: App") {
            arguments.push("app".to_string());
        }
        if parameters.contains("item: ") {
            arguments.push("item".into());
        }
        let mut place = String::new();
        if parameters.contains("place: ") {
            let outer = if node.lists.is_empty() { "" } else { "place" };
            place = self.row_place(Some(&ty), outer);
            arguments.push(format!("&{place}"));
        }
        let index = if uses(&place, "index") { "index" } else { "_" };
        let uses_item = parameters.contains("item: ") || uses(&place, "item");
        let item = if uses_item { "item" } else { "_" };
        let mut part = Part::new(String::new()).named();
        if !node.lists.is_empty() && uses(&place, "place") {
            part.lets.push("let place = place.to_string();\n".into());
        }
        let mut view = format!(
            "data_list({}_rows({}), move |{index}, {item}: &{row}| {name}({}))",
            node.ident,
            env.arguments(self.page, at).join(", "),
            arguments.join(", ")
        );
        if self.constant_truth(at, "dividers") != Some(false) {
            view.push_str(&format!(".dividers({})", self.truth(env, at, "dividers")));
        }
        view.push_str(&format!(".empty({})", self.empty_text(env, at)));
        let has_actions = node
            .node
            .events
            .get("select")
            .is_some_and(|list| !list.is_empty());
        let read = self.is_selection_read(at);
        if has_actions || read {
            let source = env.source_of(node.node);
            if source.is_none() {
                part.lets
                    .push(format!("let chosen = {};\n", env.state(self.page, at)));
            }
            let choose = self.choose_row(env, at);
            let inner = env.with_item(Code::place("row", ty));
            if let Some(select) = self.event(&inner, at, "select", &format!("row: {row}"), &choose)
            {
                view.push_str(&format!(".on_select({select})"));
            }
            if let Some(source) = source {
                let ident = &self.plan.sources[source].ident;
                view.push_str(&format!(
                    ".marked(move |row| app.data.{ident}.is_selected(row))"
                ));
            }
        }
        part.view = self.with_look(at, view);
        part
    }

    /// Whether a formula somewhere reads the chosen row of a list.
    fn is_selection_read(&self, at: usize) -> bool {
        let node = self.page.nodes[at].node;
        let env = Env::on(self.plan, self.page);
        let mut texts = Vec::new();
        let project = serde_json::to_value(self.plan.project).unwrap_or_default();
        formulas(&project, &mut texts);
        let mut names = vec![node.name.to_lowercase()];
        names.extend(
            env.source_of(node)
                .map(|s| self.plan.sources[s].source.name.to_lowercase()),
        );
        texts.iter().any(|text| {
            let text = text.to_lowercase();
            names
                .iter()
                .any(|name| text.contains(&format!("{name}.selected")))
        })
    }

    fn chart_format(&self, env: &Env<'a>, at: usize) -> String {
        let format = self.choice(env, at, "format", |format| {
            match format {
                "currency" => "NumberFormat::Currency { symbol: CURRENCY.into(), decimals: 0 }",
                "percent" => "NumberFormat::Percent(0)",
                "integer" => "NumberFormat::Fixed(0)",
                _ => "NumberFormat::Auto",
            }
            .into()
        });
        match format.as_str() {
            "NumberFormat::Auto" => String::new(),
            _ => format!(".value_format({format})"),
        }
    }

    fn chart(&self, spot: &Spot<'a>, at: usize) -> Part {
        let env = &spot.env;
        let node = &self.page.nodes[at];
        let kind = node.node.kind.as_str();
        let (rows, ty) = match env.source_of(node.node) {
            Some(source) => (
                format!(
                    "app.data.{}.rows().to_vec()",
                    self.plan.sources[source].ident
                ),
                Ty::Row(source),
            ),
            None => {
                let code = self.prop(env, at, "source");
                match code.ty {
                    Ty::Rows(source) => (format!("{}.to_vec()", code.text), Ty::Row(source)),
                    _ if written_list(&code).is_some() => {
                        (written_list(&code).unwrap_or_default().to_string(), Ty::Val)
                    }
                    _ => {
                        let text = format!("Value::List(formula::items({})?)", code.arg());
                        let code = Code {
                            ty: Ty::Val,
                            fails: true,
                            ..code
                        };
                        let text = self.settled(env, at, "source", code, text);
                        (
                            format!("formula::items({text}).unwrap_or_default()"),
                            Ty::Val,
                        )
                    }
                }
            }
        };
        let row = self.row_type(&ty);
        let inner = env.with_item(Code {
            form: Form::Ref,
            ..Code::new("row", ty)
        });
        let field = |name: &str| {
            inner
                .expr(&item_field(name))
                .unwrap_or_else(|_| Code::empty())
        };
        let field = |name: &str| {
            let code = field(name);
            if code.fails {
                Code::new(format!("row.field({})", quoted(name)), Ty::Val)
            } else {
                code
            }
        };
        let mut part = Part::new(String::new()).named();
        part.lets.push(format!("let rows = {rows};\n"));
        let category = self.prop(env, at, "category");
        let category = category.constant_text().unwrap_or_default().to_string();
        if matches!(node.node.prop("category"), Value::Formula(_)) {
            self.report(
                Some(at),
                "“Category” is a formula, which the export leaves out.",
            );
        }
        if self.constant_truth(at, "add_up") != Some(false) {
            self.report(
                Some(at),
                "“Add up same names” is not exported: the chart shows every row by itself.",
            );
        }
        let start = match kind {
            "bar_chart" => "bar_chart(rows)".to_string(),
            "pie_chart" => self.either(env, at, "donut", "donut_chart(rows)", "pie_chart(rows)"),
            _ => self.either(env, at, "area", "area_chart(rows)", "line_chart(rows)"),
        };
        let mut view = start;
        if kind == "line_chart" {
            view.push_str(".category()");
        }
        let label = field(&category);
        if category.is_empty() {
            view.push_str(&format!(".x_label(|_: &{row}| String::new())"));
        } else {
            view.push_str(&format!(".x_label(|row: &{row}| {})", label.string()));
        }
        let series = if kind == "pie_chart" {
            let value = self.prop(env, at, "value");
            let value = value.constant_text().unwrap_or_default().to_string();
            vec![Series::new(value.clone(), value)]
        } else {
            if matches!(node.node.prop("series"), Value::Formula(_)) {
                self.report(
                    Some(at),
                    "The lines are a formula, which the export leaves out.",
                );
            }
            Series::list_from(&node.node.prop("series"))
        };
        let is_single = series.len() == 1;
        for (index, series) in series.iter().enumerate() {
            let value = field(&series.field).maybe_float();
            let row_name = if uses(&value.text, "row") { "row" } else { "_" };
            let title = if series.title.is_empty() {
                &series.field
            } else {
                &series.title
            };
            view.push_str(&format!(
                ".y_opt({}, |{row_name}| {})",
                quoted(title),
                value.text
            ));
            // As in the player: a single series has the color of the application.
            let usual = is_single.then_some("accent");
            if let Some(color) = series.color.as_deref().or(usual).and_then(paint) {
                let color = match color {
                    Paint::Token(token) => {
                        format!("ColorToken::{token}.resolve(&active_theme())")
                    }
                    Paint::Raw(color) => color,
                };
                view.push_str(&format!(".color({index}, {color})"));
            }
        }
        let mut stacked = None;
        if kind == "bar_chart" && self.constant_truth(at, "stacked") != Some(false) {
            if self.constant_truth(at, "stacked").is_none() {
                stacked = Some(self.truth(env, at, "stacked"));
            } else {
                view.push_str(".stacked()");
            }
        }
        if let Some(title) = self.some_text(env, at, "title") {
            view.push_str(&format!(".title({title})"));
        }
        view.push_str(&format!(".legend({})", self.truth(env, at, "legend")));
        view.push_str(&self.chart_format(env, at));
        view.push_str(&match env.source_of(node.node) {
            Some(source) => format!(
                ".empty(app.data.{}.note(\"Nothing here yet\"))",
                self.plan.sources[source].ident
            ),
            None => ".empty(\"Nothing here yet\")".into(),
        });
        if let Some(stacked) = stacked {
            part.lets.push(format!("let chart = {view};\n"));
            view = format!("if {stacked} {{ chart.stacked() }} else {{ chart }}");
        }
        part.view = view;
        part
    }

    fn either(&self, env: &Env<'a>, at: usize, key: &str, yes: &str, no: &str) -> String {
        match self.constant_truth(at, key) {
            Some(true) => yes.into(),
            Some(false) => no.into(),
            None => {
                let truth = self.truth(env, at, key);
                format!("(if {truth} {{ {yes} }} else {{ {no} }})")
            }
        }
    }

    // Inputs

    fn value_of(&self, env: &Env<'a>, at: usize) -> String {
        let node = &self.page.nodes[at];
        let prop = node
            .spec
            .and_then(|spec| spec.value_prop)
            .unwrap_or("value");
        let code = self.known(Some(at), "value", env.part_field(self.page, at, prop));
        if code.text.contains("_value(") {
            self.value_function(env, at);
        }
        code.text
    }

    /// `<name>_value`: what was entered, or the result of the formula in the
    /// prop.
    fn value_function(&self, env: &Env<'a>, at: usize) {
        let node = &self.page.nodes[at];
        let start = format!("fn {}_value(", node.ident);
        if self
            .functions
            .borrow()
            .iter()
            .any(|(_, text)| text.contains(&start))
        {
            return;
        }
        let ty = input_type(&node.node.kind);
        let prop = node
            .spec
            .and_then(|spec| spec.value_prop)
            .unwrap_or("value");
        if start_constant(&node.node.prop(prop), &ty).is_some() {
            return;
        }
        let code = self.prop(env, at, prop);
        let (code, text) = match ty {
            Ty::OptNum => {
                let code = code.maybe_float();
                (code.clone(), code.text)
            }
            Ty::Num => {
                let code = code.float();
                (code.clone(), code.text)
            }
            Ty::Count => {
                let code = code.float();
                let text = format!("{}.max(1.0) as usize", code.atom());
                (code, text)
            }
            Ty::Bool => {
                let code = code.truth();
                (code.clone(), code.text)
            }
            _ => (code.clone(), code.string()),
        };
        let code = Code {
            ty: ty.clone(),
            ..code
        };
        let text = self.settled(env, at, "start", code, text);
        let state = env.state(self.page, at);
        let mut params = vec!["app: App".to_string()];
        let body = match text.strip_suffix("()") {
            Some(name) if name.starts_with("formula::") && is_plain_call(&text) => {
                format!("{state}.value_or({name})")
            }
            _ => format!("{state}.value_or(|| {text})"),
        };
        if !node.lists.is_empty() {
            params.extend(self.row_params(env).iter().map(|(name, ty)| {
                let used = uses(&body, name);
                format!("{}{name}: {ty}", if used { "" } else { "_" })
            }));
        }
        self.add(
            Section::Values,
            format!(
                "\n{}fn {}_value({}) -> {} {{\n{body}\n}}\n",
                comment("///", &format!("What “{}” holds.", self.title(at))),
                node.ident,
                params.join(", "),
                ty.name()
            ),
        );
    }

    fn input(&self, spot: &Spot<'a>, at: usize) -> Part {
        let env = &spot.env;
        let node = self.page.nodes[at].node;
        let kind = node.kind.as_str();
        let mut part = Part::new(String::new()).named();
        part.lets
            .push(format!("let input = {};\n", env.state(self.page, at)));
        let value = self.value_of(env, at);
        // Inside the function the state has a short name.
        let state = env.state(self.page, at);
        let value = value.replace(&state, "input");
        let ty = input_type(kind);
        let label = self.some_text(env, at, "label");
        let disabled = self.enabled(spot, at).map(|enabled| negated(&enabled));
        let name = match &label {
            Some(label) => label.clone(),
            None => match kind {
                "text_field" | "text_area" | "select" | "combo_box" | "date_picker" => self
                    .some_text(env, at, "placeholder")
                    .unwrap_or_else(|| quoted(&node.name)),
                _ => quoted(&node.name),
            },
        };
        let limit = match node.prop("max_length") {
            Value::Number(most) if most > 0.0 => Some(format!("{}", most as usize)),
            Value::Formula(_) => Some(self.whole(env, at, "max_length")),
            _ => None,
        };
        let new = match (kind, &limit) {
            (_, Some(limit)) => format!("shortened(text, {limit})"),
            ("text_field" | "text_area", None) => "text.to_string()".into(),
            _ => "value".into(),
        };
        let argument = if new == "value" { "value" } else { "text" };
        let mut set = String::new();
        let saved = self.save_to(env, at, &ty);
        if saved.is_empty() {
            set.push_str(&format!("input.set({new});"));
        } else {
            if new != "value" {
                set.push_str(&format!("let value = {new};"));
            }
            set.push_str("input.set(value.clone());");
            if ty.is_copy() {
                set = set.replace("value.clone()", "value");
            }
            set.push_str(&saved);
        }
        let change = self
            .event(env, at, "change", argument, &set)
            .unwrap_or_default();
        let submit = self.event(env, at, "submit", "_", "");
        let placeholder = match node_has(node, "placeholder") {
            true => self.some_text(env, at, "placeholder"),
            false => None,
        };
        let mut end = String::new();
        if let Some(placeholder) = placeholder {
            end.push_str(&format!(".placeholder({placeholder})"));
        }
        if let Some(disabled) = &disabled {
            end.push_str(&format!(".disabled({disabled})"));
        }
        let borrowed = |value: &str| {
            if value.starts_with('"') {
                value.to_string()
            } else {
                format!("&{value}")
            }
        };
        let control = match kind {
            "text_field" => {
                let mode = self.fixed_choice(at, "mode");
                let mut view = format!("text_field({value}).label({name}){end}");
                if mode == "password" {
                    view.push_str(".masked(true)");
                }
                view.push_str(&format!(".on_change({change})"));
                if let Some(submit) = submit {
                    view.push_str(&format!(".on_submit({submit})"));
                }
                view
            }
            "text_area" => format!(
                "text_area({value}).label({name}).rows({}){end}.on_change({change})",
                self.whole(env, at, "rows")
            ),
            "number_field" => {
                let decimals = self.whole(env, at, "decimals");
                let mut view = format!(
                    "number_input(input, {value}, {decimals}, {change}).label({name}).step({}){end}",
                    self.float(env, at, "step", "f64")
                );
                if let Some(range) = self.range(env, at) {
                    view.push_str(&range);
                }
                if let Some(submit) = submit {
                    view.push_str(&format!(".on_submit({submit})"));
                }
                view
            }
            "checkbox" => format!("checkbox({name}).checked({value}){end}.on_toggle({change})"),
            "switch" => format!("switch({name}).on({value}){end}.on_toggle({change})"),
            "radio" => {
                part.lets.push(format!(
                    "let options = texts({});\n",
                    self.options(env, at, "options")
                ));
                part.lets.push(format!("let value = {value};\n"));
                part.lets.push(
                    "let selected = options.iter().position(|option| *option == value);\n".into(),
                );
                let horizontal = self.fixed_choice(at, "direction") == "horizontal";
                format!(
                    "radio_group(options.clone()).label({name}).selected(selected){}{end}\
                     .on_select(with_name(options, {change}))",
                    if horizontal { ".horizontal()" } else { "" }
                )
            }
            "slider" => {
                let (min, max) = (
                    self.float(env, at, "min", "f32"),
                    self.float(env, at, "max", "f32"),
                );
                let change = match change.contains("|value| {") {
                    true => change.replacen(
                        "|value| {",
                        "|value: f32| {\nlet value = f64::from(value);\n",
                        1,
                    ),
                    false => change.replacen("|value|", "|value: f32|", 1).replacen(
                        "input.set(value)",
                        "input.set(f64::from(value))",
                        1,
                    ),
                };
                let view = format!(
                    "slider({value} as f32).range({min}..={max}).step({}).label({name}){end}\
                     .on_change({change})",
                    self.float(env, at, "step", "f32")
                );
                match self.constant_truth(at, "show_value") {
                    Some(false) => view,
                    Some(true) => format!("with_number({value}, {view})"),
                    None => {
                        let show = self.truth(env, at, "show_value");
                        format!(
                            "if {show} {{ with_number({value}, {view}) }} else {{ {view}.into() }}"
                        )
                    }
                }
            }
            "file_picker" => {
                let extensions = self.options(env, at, "extensions");
                let extensions = if extensions == "[]" {
                    "Vec::new()".to_string()
                } else {
                    format!("texts({extensions})")
                };
                let button = self.text(env, at, "button_label");
                let clear = self
                    .event(
                        env,
                        at,
                        "change",
                        "",
                        &set.replace("(value", "(String::new()"),
                    )
                    .unwrap_or_default();
                let change = if change.trim_start().starts_with('{') {
                    part.lets
                        .push(format!("let chosen = std::rc::Rc::new({change});\n"));
                    "{ let chosen = chosen.clone(); move |path| chosen(path) }".to_string()
                } else {
                    change
                };
                format!(
                    "file_field({value}).label({name}).button_label({button}){end}\
                     .on_browse(move || app.ui.choose_file({extensions}, {change}))\
                     .on_clear({clear})"
                )
            }
            "select" => {
                let options = self.options(env, at, "options");
                let body = format!(
                    "let input = {state};\n\
                     dropdown({}, input, texts({options}), {}, {change}).label({name}){end}",
                    self.key(env, at),
                    borrowed(&value)
                );
                let call = self.popup(env, at, "list", "Select", body);
                self.raise(at, format!("[{call}.popup()]"));
                format!("{call}.trigger()")
            }
            "combo_box" => {
                let options = self.options(env, at, "options");
                let other = self.truth(env, at, "allow_other");
                let body = format!(
                    "let input = {state};\n\
                     autocomplete({}, input, texts({options}), {}, {change}).label({name}){end}",
                    self.key(env, at),
                    borrowed(&value)
                );
                let _checked_with_the_form = other;
                let call = self.popup(env, at, "list", "ComboBox", body);
                self.raise(at, format!("{call}.overlays()"));
                format!("{call}.field()")
            }
            _ => {
                let mut limits = String::new();
                for key in ["min", "max"] {
                    if let Some(day) = self.some_text(env, at, key) {
                        limits.push_str(&match day.starts_with('"') {
                            true => format!("if let Some(day) = read_date({day}) {{ picker = picker.{key}(day); }}\n"),
                            false => format!("if let Some(day) = read_date(&{day}) {{ picker = picker.{key}(day); }}\n"),
                        });
                    }
                }
                let picker = format!(
                    "date_field({}, input, {}, {change}).label({name}){end}",
                    self.key(env, at),
                    borrowed(&value)
                );
                let body = if limits.is_empty() {
                    format!("let input = {state};\n{picker}")
                } else {
                    format!("let input = {state};\nlet mut picker = {picker};\n{limits}picker")
                };
                let call = self.popup(env, at, "calendar", "DatePicker", body);
                self.raise(at, format!("[{call}.panel()]"));
                format!("{call}.field()")
            }
        };
        let own_label = matches!(kind, "checkbox" | "switch");
        let required = self.constant_truth(at, "required");
        let help = self.some_text(env, at, "help");
        let checked = self.is_checked(at);
        let title = match (&label, own_label) {
            (Some(label), false) => label.clone(),
            _ => "\"\"".into(),
        };
        let required = match required {
            Some(required) => required.to_string(),
            None => self.truth(env, at, "required"),
        };
        let mut view = format!("labelled({title}, {required}, {control})");
        if let Some(help) = &help {
            view.push_str(&format!(".help({help})"));
        }
        if checked {
            view.push_str(".error(input.error())");
        } else if help.is_none() && title == "\"\"" {
            view = control;
        }
        if !uses(&view, "input") && !part.lets.iter().skip(1).any(|line| uses(line, "input")) {
            part.lets.remove(0);
        }
        part.view = view;
        part
    }

    fn range(&self, env: &Env<'a>, at: usize) -> Option<String> {
        let node = self.page.nodes[at].node;
        let end = |key: &str, open: &str| match node.prop(key) {
            Value::Empty => open.to_string(),
            _ => self.float(env, at, key, "f64"),
        };
        if node.prop("min") == Value::Empty && node.prop("max") == Value::Empty {
            return None;
        }
        Some(format!(
            ".range({}, {})",
            end("min", "f64::NEG_INFINITY"),
            end("max", "f64::INFINITY")
        ))
    }

    /// Writes the new value into the variable of `save_to` as well.
    fn save_to(&self, env: &Env<'a>, at: usize, ty: &Ty) -> String {
        let node = self.page.nodes[at].node;
        let name = match node.prop("save_to") {
            Value::Text(name) if !name.trim().is_empty() => name,
            Value::Formula(_) => {
                self.report(
                    Some(at),
                    "“Save to” is a formula, which the export leaves out.",
                );
                return String::new();
            }
            _ => return String::new(),
        };
        let Some(variable) = env.plan.variable(name.trim()) else {
            self.report(Some(at), &format!("There is no variable “{name}”."));
            return String::new();
        };
        let value = Code::new("value", ty.clone());
        let value = crate::action::for_variable(variable.kind, &value);
        let value = if value.contains('?') {
            value.replace('?', ".unwrap_or_default()")
        } else {
            value
        };
        format!("app.vars.{}.set({value});", variable.ident)
    }

    /// Whether an input has something to check.
    pub fn is_checked(&self, at: usize) -> bool {
        let node = &self.page.nodes[at];
        let is_input = node.spec.is_some_and(|spec| spec.is_input());
        let rule = |key: &str| {
            let value = node.node.prop(key);
            !matches!(value, Value::Empty | Value::Bool(false))
        };
        let kind = node.node.kind.as_str();
        is_input
            && (rule("required")
                || rule("valid_when")
                || kind == "number_field"
                || kind == "date_picker"
                    && (rule_set(node.node, "min") || rule_set(node.node, "max"))
                || kind == "combo_box" && !rule("allow_other")
                || kind == "text_field"
                    && matches!(node.node.prop("mode").as_text(), Some("email" | "url")))
    }

    /// `<name>_problem`: why an input cannot be used. Gives the call.
    pub fn problem(&self, env: &Env<'a>, at: usize) -> String {
        let node = &self.page.nodes[at];
        let start = format!("fn {}_problem(", node.ident);
        let known = self
            .functions
            .borrow()
            .iter()
            .find(|(_, text)| text.contains(&start))
            .map(|(_, text)| text.clone());
        if let Some(function) = known {
            return format!(
                "{}_problem({})",
                node.ident,
                self.arguments_of(env, &function)
            );
        }
        // Inside the function the row is a parameter.
        let mut own = env.clone();
        if let Some(item) = &mut own.item {
            item.form = Form::Ref;
        }
        own.place = "place";
        own.result = None;
        let env_own = &own;
        let mut body = String::new();
        // Nobody can correct an input that is hidden or switched off.
        let mut above = Some(at);
        let mut used = Vec::new();
        while let Some(now) = above {
            let part = &self.page.nodes[now];
            for (what, when) in [
                ("visible", &part.node.visible_when),
                ("enabled", &part.node.enabled_when),
            ] {
                if let Some(when) = when {
                    used.push(self.condition(env_own, now, what, when));
                }
            }
            above = part.parent;
        }
        if !used.is_empty() {
            let all: Vec<String> = used.iter().map(|when| negated(when)).collect();
            body.push_str(&format!("if {} {{ return None; }}\n", all.join(" || ")));
        }
        let kind = node.node.kind.as_str();
        let ty = input_type(kind);
        let value = self.value_of(env_own, at);
        let blank = match ty {
            Ty::OptNum => "value.is_none()",
            Ty::Bool => "!value",
            Ty::Num => "false",
            _ => "value.trim().is_empty()",
        };
        let mut rules = String::new();
        let own = self.some_text(env_own, at, "invalid_message");
        let why = |usual: &str| match &own {
            Some(own) if own.starts_with('"') => format!("return Some({own}.into());"),
            Some(own) => format!("return Some({own});"),
            None => format!("return Some({}.into());", quoted(usual)),
        };
        // Once it has to be filled in, the other rules do not ask again.
        let filled = match self.constant_truth(at, "required") {
            Some(true) => String::new(),
            _ => format!("!{blank} && "),
        };
        if kind == "number_field" {
            let unreadable = format!("{}.is_unreadable()", env_own.state(self.page, at));
            rules.push_str(&format!(
                "if {unreadable} {{ return Some(\"Enter a number.\".into()); }}\n"
            ));
        }
        let required = match self.constant_truth(at, "required") {
            Some(false) => None,
            Some(true) => Some(blank.to_string()),
            None => Some(format!(
                "{} && {blank}",
                self.truth(env_own, at, "required")
            )),
        };
        if let Some(when) = required.filter(|_| blank != "false") {
            let what = match kind {
                "checkbox" | "switch" => "This has to be on.",
                "radio" | "select" | "file_picker" | "date_picker" => "Choose something.",
                _ => "Fill this in.",
            };
            rules.push_str(&format!("if {when} {{ {} }}\n", why(what)));
        }
        if let Some(mode @ ("email" | "url")) = node.node.prop("mode").as_text() {
            let (check, what) = match mode {
                "email" => ("is_email", "Enter an email address."),
                _ => (
                    "is_web_address",
                    "Enter an address that starts with https://.",
                ),
            };
            rules.push_str(&format!(
                "if {filled}!{check}(&value) {{ {} }}\n",
                why(what)
            ));
        }
        if kind == "combo_box" && self.constant_truth(at, "allow_other") != Some(true) {
            let options = self.options(env_own, at, "options");
            let mut when = format!("{filled}!texts({options}).contains(&value)");
            if self.constant_truth(at, "allow_other").is_none() {
                when = format!("!{} && {when}", self.truth(env_own, at, "allow_other"));
            }
            rules.push_str(&format!(
                "if {when} {{ return Some(\"Choose something from the list.\".into()); }}\n"
            ));
        }
        if kind == "number_field" {
            let limit =
                |key: &str| rule_set(node.node, key).then(|| self.float(env_own, at, key, "f64"));
            let plain = |key: &str| match node.node.prop(key) {
                Value::Number(limit) => Some(Value::Number(limit).to_text()),
                _ => None,
            };
            let (when, what) = match (limit("min"), limit("max")) {
                (None, None) => (None, String::new()),
                (Some(min), None) => (
                    Some(format!("value < {min}")),
                    plain("min").map_or("This is too little.".into(), |min| {
                        format!("Enter {min} or more.")
                    }),
                ),
                (None, Some(max)) => (
                    Some(format!("value > {max}")),
                    plain("max").map_or("This is too much.".into(), |max| {
                        format!("Enter {max} or less.")
                    }),
                ),
                (Some(min), Some(max)) => (
                    Some(format!("!({min}..={max}).contains(&value)")),
                    match (plain("min"), plain("max")) {
                        (Some(min), Some(max)) => format!("Enter a number from {min} to {max}."),
                        _ => "This is too little or too much.".into(),
                    },
                ),
            };
            if let Some(when) = when {
                rules.push_str(&format!(
                    "if value.is_some_and(|value| {when}) {{ {} }}\n",
                    why(&what)
                ));
            }
        }
        if kind == "date_picker" {
            let mut ends = Vec::new();
            for (key, sign) in [("min", "<"), ("max", ">")] {
                if let Some(limit) = self.some_text(env_own, at, key) {
                    ends.push(match limit.starts_with('"') {
                        true => format!("value.as_str() {sign} {limit}"),
                        // A limit that is empty is none.
                        false => {
                            rules.push_str(&format!("let {key} = {limit};\n"));
                            format!("(!{key}.is_empty() && value {sign} {key})")
                        }
                    });
                }
            }
            if !ends.is_empty() {
                let outside = ends.join(" || ");
                let outside = if ends.len() > 1 && !filled.is_empty() {
                    format!("({outside})")
                } else {
                    outside
                };
                rules.push_str(&format!(
                    "if {filled}{outside} {{ {} }}\n",
                    why("Choose another day.")
                ));
            }
        }
        if node.node.prop("valid_when") != Value::Empty {
            let valid = self.truth(env_own, at, "valid_when");
            rules.push_str(&format!(
                "if {} {{ {} }}\n",
                negated(&valid),
                why("Check this.")
            ));
        }
        if uses(&rules, "value") {
            body.push_str(&format!("let value = {value};\n"));
        }
        body.push_str(&rules);
        body.push_str("None");
        let params = self.row_params(env_own);
        let params: Vec<(&str, String)> = params
            .iter()
            .map(|(name, ty)| (name.as_str(), ty.clone()))
            .collect();
        let function = self.function(Function {
            doc: comment(
                "///",
                &format!("Why “{}” cannot be used, if it cannot.", self.title(at)),
            ),
            start: "fn",
            name: format!("{}_problem", node.ident),
            params: &params,
            result: " -> Option<String>".into(),
            body,
        });
        let arguments = self.arguments_of(env, &function);
        self.add(Section::Values, function);
        format!("{}_problem({arguments})", node.ident)
    }

    // Events

    /// A closure for an event. `argument` is the parameter it gets and `first`
    /// is what it does before the actions. Nothing when it would do nothing.
    fn event(
        &self,
        env: &Env<'a>,
        at: usize,
        key: &str,
        argument: &str,
        first: &str,
    ) -> Option<String> {
        let node = &self.page.nodes[at];
        let none = Vec::new();
        let actions = node.node.events.get(key).unwrap_or(&none);
        if actions.is_empty() && first.is_empty() {
            return None;
        }
        // What the event is about is owned by the closure.
        let mut inside = env.clone();
        if let Some(item) = &mut inside.item {
            item.form = Form::Place;
        }
        inside.place = "&place";
        inside.result = None;
        let mut statements = first.replace(".of(place)", ".of(&place)");
        if !actions.is_empty() {
            statements.push_str(&self.run(&inside, at, key, actions));
        }
        // The last one who needs the row may have it.
        if statements.matches("row").count() == 1 {
            statements = statements.replace("row.clone()", "row");
        }
        let single = statements.trim_end_matches(';');
        let one = !single.contains(';') && !single.contains("let ") && !single.starts_with("if ");
        let body = if one {
            single.to_string()
        } else {
            format!("{{ {statements} }}")
        };
        let mut captured = String::new();
        if let Some(item) = &env.item {
            let given = argument.starts_with(&format!("{}:", item.text));
            if !given && uses(&body, &item.text) {
                captured.push_str(&format!("let {0} = {0}.clone();\n", item.text));
            }
        }
        if uses(&body, "place") {
            captured.push_str("let place = place.to_string();\n");
        }
        let argument = match argument {
            "" => String::new(),
            name => {
                let word = name.split(':').next().unwrap_or(name);
                if word == "_" || uses(&body, word) {
                    name.to_string()
                } else {
                    format!("_{name}")
                }
            }
        };
        let moves = [
            "app", "input", "chosen", "table", "part", "item", "row", "place", "options", "names",
        ]
        .iter()
        .any(|name| uses(&body, name));
        let start = if moves { "move " } else { "" };
        let closure = format!("{start}|{argument}| {body}");
        Some(if captured.is_empty() {
            closure
        } else {
            format!("{{\n{captured}{closure}\n}}")
        })
    }

    /// The statement that runs the actions of an event.
    pub fn run(&self, env: &Env<'a>, at: usize, key: &str, actions: &[Action]) -> String {
        if let [action] = actions {
            if is_simple(self, action) {
                let text = self.step(env, action, Some(at));
                if !text.contains('?')
                    && !text.contains(".await")
                    && text.trim_end().lines().count() == 1
                {
                    return text;
                }
            }
        }
        let node = &self.page.nodes[at];
        let name = self.event_name(at, key);
        let title = node
            .spec
            .and_then(|spec| spec.event(key))
            .map_or(key, |event| event.title);
        let start = format!("async fn {name}(");
        let known = self
            .functions
            .borrow()
            .iter()
            .find(|(_, text)| text.contains(&start))
            .map(|(_, text)| text.clone());
        let function = known.unwrap_or_else(|| {
            let doc = describe_event(title, actions, &self.plan.named);
            let doc = format!("“{}”. {doc}.", self.title(at));
            let mut params: Vec<(&str, String)> = Vec::new();
            if let Some(item) = &env.item {
                params.push((item.text.as_str(), self.row_type(&item.ty)));
            }
            params.push(("place", "String".into()));
            let body = self.steps(env, actions, Some(at));
            // A button and the Enter key of an input often do the same.
            let twin = env.lists.is_empty().then(|| self.twin(&body)).flatten();
            if let Some(twin) = twin.filter(|_| env.item.is_none()) {
                if key == "click" {
                    self.name_after_click(twin, &name);
                }
                return self.share(
                    twin,
                    &format!("“{}”: {}", self.title(at), first_lower(title)),
                );
            }
            let function = self.function(Function {
                doc: comment("///", &doc),
                start: "async fn",
                name: name.clone(),
                params: &params,
                result: " -> Result".into(),
                body,
            });
            self.add(Section::Events, function.clone());
            function
        });
        let head = head(&function);
        let mut arguments = Vec::new();
        if head.contains("app: App") {
            arguments.push("app".to_string());
        }
        if let Some(item) = &env.item {
            if head.contains(&format!("{}: ", item.text)) {
                // A row the closure got for itself can be given away.
                let own = item.text == "row";
                arguments.push(if own {
                    "row".into()
                } else {
                    format!("{}.clone()", item.text)
                });
            }
        }
        if head.contains("place: ") {
            arguments.push("place.clone()".into());
        }
        let called = head
            .trim_start_matches("fn ")
            .split('(')
            .next()
            .unwrap_or(&name);
        let call = format!("{called}({})", arguments.join(", "));
        if env.lists.is_empty() {
            format!("app.ui.run({call});")
        } else {
            format!("app.ui.run_in({}, {call});", env.place)
        }
    }

    /// “Sign in” says more than the input whose Enter key does the same.
    fn name_after_click(&self, twin: usize, name: &str) {
        let functions = self.functions.borrow();
        let text = &functions[twin].1;
        let old = text
            .split_once("async fn ")
            .and_then(|(_, rest)| rest.split_once('('));
        let Some((old, _)) = old.filter(|(old, _)| !old.ends_with("_clicked")) else {
            return;
        };
        let mut renamed = self.renamed.borrow_mut();
        if !renamed.iter().any(|(known, _)| known == old) {
            renamed.push((old.to_string(), name.to_string()));
        }
    }

    /// The function of another event with the same body.
    fn twin(&self, body: &str) -> Option<usize> {
        let end = format!(" -> Result {{\n{body}\n}}\n");
        let functions = self.functions.borrow();
        let same = |(section, text): &(Section, String)| {
            *section == Section::Events && text.contains("async fn ") && text.ends_with(&end)
        };
        functions.iter().position(same)
    }

    /// Says in the comment of a function that another event uses it too.
    fn share(&self, twin: usize, who: &str) -> String {
        let function = &mut self.functions.borrow_mut()[twin].1;
        let also = comment("///", &format!("Also for {who}."));
        if !function.contains(&also) {
            *function = function.replacen("async fn ", &format!("{also}async fn "), 1);
        }
        function.clone()
    }

    /// Such as `save_clicked`. The same event always has the same name.
    fn event_name(&self, at: usize, key: &str) -> String {
        let end = match key {
            "click" => "clicked",
            "change" => "changed",
            "submit" => "submitted",
            "select" => "selected",
            "open" => "opened",
            "close" => "closed",
            other => other,
        };
        format!("{}_{end}", self.page.nodes[at].ident)
    }
}

/// A colour in generated code.
pub enum Paint {
    Token(String),
    Raw(String),
}

pub fn paint(color: &str) -> Option<Paint> {
    if color.starts_with('#') {
        let rgb = studio_model::style::parse_hex(color)? >> 8;
        return Some(Paint::Raw(format!("Color::hex(0x{rgb:06X})")));
    }
    studio_model::style::COLORS
        .iter()
        .any(|known| known.token == color)
        .then(|| Paint::Token(pascal_of(color)))
}

fn pascal_of(name: &str) -> String {
    let mut out = String::new();
    for part in name.split(['_', '.']).filter(|part| !part.is_empty()) {
        out.push_str(&part[..1].to_uppercase());
        out.push_str(&part[1..]);
    }
    out
}

pub fn icon_name(name: &str) -> String {
    format!("IconName::{}", pascal_of(name))
}

/// The parameters and the result of a function, without its body.
fn head(function: &str) -> &str {
    let start = function.find("fn ").unwrap_or(0);
    let end = function[start..]
        .find("{\n")
        .map_or(function.len(), |at| start + at);
    &function[start..end]
}

fn node_has(node: &studio_model::Node, key: &str) -> bool {
    let spec = studio_model::catalog::component(&node.kind);
    spec.is_some_and(|spec| spec.prop(key).is_some())
}

fn rule_set(node: &studio_model::Node, key: &str) -> bool {
    !matches!(node.prop(key), Value::Empty) && node.prop(key).as_text() != Some("")
}

/// Kinds that have no height of their own.
fn needs_height(kind: &str) -> bool {
    matches!(
        kind,
        "table" | "list" | "scroll" | "split" | "line_chart" | "bar_chart" | "pie_chart"
    )
}

/// The type of what a component remembers, and the function that makes it.
pub fn state_type(node: &studio_model::Node) -> Option<(&'static str, &'static str)> {
    Some(match node.kind.as_str() {
        "text_field" | "text_area" | "radio" | "file_picker" | "breadcrumb" => {
            ("Input<String>", "Input::new")
        }
        "select" => ("Input<String, SelectState>", "Input::new"),
        "combo_box" | "menu_button" => ("Input<String, MenuState>", "Input::new"),
        "date_picker" => ("Input<String, DatePickerState>", "Input::new"),
        "number_field" => ("Input<Option<f64>, String>", "Input::new"),
        "checkbox" | "switch" | "dialog" => ("Input<bool>", "Input::new"),
        "slider" => ("Input<f64>", "Input::new"),
        "tabs" | "pagination" => ("Input<usize>", "Input::new"),
        "table" => ("TableMemory", "TableMemory::new"),
        "list" => ("Input<Value>", "Input::new"),
        _ => return None,
    })
}

fn steps(steps: f64) -> Option<Result<u32, f64>> {
    const NAMED: [f64; 10] = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 8.0, 10.0, 12.0, 0.0];
    if steps == 0.0 {
        return None;
    }
    Some(if NAMED.contains(&steps) {
        Ok(steps as u32)
    } else {
        Err(steps)
    })
}

/// `S4` for 4 steps, when there is such a token.
fn space(steps: f64) -> Option<String> {
    let name = match steps {
        0.5 => "S0_5".to_string(),
        1.5 => "S1_5".into(),
        2.5 => "S2_5".into(),
        steps if studio_model::style::SPACE_STEPS.contains(&steps) => format!("S{steps}"),
        _ => return None,
    };
    Some(format!("SpaceToken::{name}"))
}

fn padding(edges: &Edges) -> String {
    let Edges {
        top,
        right,
        bottom,
        left,
        ..
    } = *edges;
    if top == right && right == bottom && bottom == left {
        return match steps(top) {
            None => String::new(),
            Some(Ok(steps)) => format!(".p_{steps}()"),
            Some(Err(steps)) => match space(steps) {
                Some(token) => format!(".p({token})"),
                None => format!(
                    ".p_raw(Insets::all(active_theme().space({})))",
                    number(steps)
                ),
            },
        };
    }
    let known = |steps: f64| steps == 0.0 || space(steps).is_some();
    if ![top, right, bottom, left].into_iter().all(known) {
        let side = |steps: f64| format!("active_theme().space({})", number(steps));
        return format!(
            ".p_raw(Insets {{ top: {}, right: {}, bottom: {}, left: {} }})",
            side(top),
            side(right),
            side(bottom),
            side(left)
        );
    }
    let mut out = String::new();
    let mut add = |name: &str, steps: f64| {
        if let Some(token) = space(steps).filter(|_| steps != 0.0) {
            out.push_str(&format!(".{name}({token})"));
        }
    };
    if left == right {
        add("px", left);
    } else {
        add("pl", left);
        add("pr", right);
    }
    if top == bottom {
        add("py", top);
    } else {
        add("pt", top);
        add("pb", bottom);
    }
    out
}

fn look(layout: &Layout) -> String {
    let mut out = String::new();
    match layout.background.as_deref().and_then(paint) {
        Some(Paint::Token(token)) => out.push_str(&format!(".bg(ColorToken::{token})")),
        Some(Paint::Raw(color)) => out.push_str(&format!(".bg_raw({color})")),
        None => {}
    }
    if let Some(radius) = layout.radius.as_deref().filter(|radius| *radius != "none") {
        out.push_str(&format!(".rounded(RadiusToken::{})", pascal_of(radius)));
    }
    out
}

fn both(outer: Option<&str>, own: &str) -> String {
    match outer {
        None => own.to_string(),
        Some(outer) => {
            let side = |text: &str| {
                if text.contains("||") || text.starts_with("if ") {
                    format!("({text})")
                } else {
                    text.to_string()
                }
            };
            format!("{} && {}", side(outer), side(own))
        }
    }
}

/// The opposite of a condition.
pub fn negated(condition: &str) -> String {
    let loose = condition.contains(" && ")
        || condition.contains(" || ")
        || condition.contains(' ') && !condition.ends_with(')');
    let loose = loose
        || condition.starts_with("if ")
        || [" > ", " < ", " == ", " != ", " >= ", " <= "]
            .iter()
            .any(|sign| condition.contains(sign));
    let mut code = Code::new(condition, Ty::Bool);
    code.loose = loose;
    not(&code).text
}

/// `div().child(x)` is just `x`.
fn single_child(view: &str) -> Option<String> {
    let inner = view.strip_prefix("div()")?;
    let inner = match inner.strip_prefix(".gap_") {
        Some(rest) => &rest[rest.find("()")? + 2..],
        None => inner,
    };
    let inner = inner.strip_prefix(".child(")?.strip_suffix(')')?;
    let mut depth = 0;
    let mut quoted = false;
    let mut before = ' ';
    for c in inner.chars() {
        match c {
            '"' if before != '\\' => quoted = !quoted,
            '(' if !quoted => depth += 1,
            ')' if !quoted => depth -= 1,
            _ => {}
        }
        if depth < 0 {
            return None;
        }
        before = c;
    }
    (!inner.starts_with("if ")).then(|| inner.to_string())
}

fn item_field(path: &str) -> studio_model::Expr {
    let source = path.split('.').fold("item".to_string(), |of, name| {
        format!("{of}[{}]", formula_text(name))
    });
    studio_model::parse(&source)
        .unwrap_or_else(|_| studio_model::parse("EMPTY").expect("a formula of one word"))
}

fn formula_text(text: &str) -> String {
    format!("\"{}\"", text.replace('"', "\"\""))
}

/// `[one]` without its brackets.
fn in_brackets(text: &str) -> Option<&str> {
    text.strip_prefix('[')
        .and_then(|text| text.strip_suffix(']'))
}

fn overlays_body(overlays: &[String]) -> String {
    let single = |text: &String| in_brackets(text).map(str::to_string);
    if let Some(all) = overlays.iter().map(single).collect::<Option<Vec<_>>>() {
        return format!("vec![{}]", all.join(", "));
    }
    let mut body = String::from("let mut overlays = Vec::new();\n");
    for overlay in overlays {
        match in_brackets(overlay) {
            Some(one) => body.push_str(&format!("overlays.push({one});\n")),
            // For every row.
            None if overlay.starts_with("for ") => body.push_str(overlay),
            None => body.push_str(&format!("overlays.extend({overlay});\n")),
        }
    }
    body.push_str("overlays");
    body
}

/// Every text of a JSON value that can hold a formula.
fn formulas(json: &serde_json::Value, out: &mut Vec<String>) {
    match json {
        serde_json::Value::String(text) => out.push(text.clone()),
        serde_json::Value::Array(items) => items.iter().for_each(|item| formulas(item, out)),
        serde_json::Value::Object(fields) => fields.values().for_each(|item| formulas(item, out)),
        _ => {}
    }
}

/// The functions somebody calls. Some components cannot use everything that can
/// be set for them, such as a grid that is switched off.
fn used_from(start: &str, functions: Vec<String>) -> Vec<String> {
    let mut used = vec![false; functions.len()];
    let calls: Vec<String> = functions
        .iter()
        .map(|text| {
            let name = text.split_once("fn ").map_or("", |(_, rest)| rest);
            name.split('(').next().unwrap_or_default().to_string()
        })
        .collect();
    let mut waiting = vec![start];
    while let Some(text) = waiting.pop() {
        for (at, name) in calls.iter().enumerate() {
            if !used[at] && mentions(text, name) {
                used[at] = true;
                waiting.push(&functions[at]);
            }
        }
    }
    let used = functions.iter().zip(used).filter(|(_, used)| *used);
    used.map(|(text, _)| text.clone()).collect()
}

/// Whether a method can follow without parentheses: `a.b(c d)`.
fn is_one_call(code: &str) -> bool {
    let mut depth = 0;
    let mut quoted = false;
    let mut before = ' ';
    for c in code.chars() {
        match c {
            '"' if before != '\\' => quoted = !quoted,
            _ if quoted => {}
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            ' ' | '!' if depth == 0 => return false,
            _ => {}
        }
        before = c;
    }
    true
}

/// How an icon starts that is found while the application runs.
const ICON_BY_NAME: &str = "icon_named(";

fn add_icon(view: &mut String, icon: &str) {
    if icon.starts_with(ICON_BY_NAME) {
        *view = format!("when_some({view}, {icon}, |view, icon| view.icon(icon))");
    } else {
        view.push_str(&format!(".icon({icon})"));
    }
}

/// `vec![…]` when a list is written out.
fn written_list(code: &Code) -> Option<&str> {
    let list = code.text.strip_prefix("Value::List(")?.strip_suffix(')')?;
    (!code.fails && list.starts_with("vec![")).then_some(list)
}

/// `path::name(…)` and nothing after it.
pub fn is_plain_call(code: &str) -> bool {
    let Some((path, rest)) = code.split_once('(') else {
        return false;
    };
    let is_path = path
        .chars()
        .all(|c| c.is_alphanumeric() || matches!(c, ':' | '_'));
    let mut depth = 1;
    let mut quoted = false;
    let mut before = ' ';
    for (at, c) in rest.char_indices() {
        match c {
            '"' if before != '\\' => quoted = !quoted,
            _ if quoted => {}
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return is_path && at + 1 == rest.len();
        }
        before = c;
    }
    false
}

fn first_lower(text: &str) -> String {
    let mut chars = text.chars();
    let first = chars.next().map(|c| c.to_lowercase().to_string());
    first.unwrap_or_default() + chars.as_str()
}

pub fn is_password(node: &studio_model::Node) -> bool {
    node.kind == "text_field" && node.prop("mode").as_text() == Some("password")
}
