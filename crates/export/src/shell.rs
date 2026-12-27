//! Everything around the pages and the data: the window, the state, the tests
//! and the files a Rust project has.

use studio_model::{Appearance, Navigation, Preset, SourceKind, Value, VariableKind};

use crate::code::{number, quoted, Code, Ty};
use crate::kit;
use crate::lower::Env;
use crate::page::{comment, icon_name, mentions, paint, Paint};
use crate::plan::{Plan, VariablePlan};
use crate::SilkaSource;

/// What the parts of a page module are, for `pages/mod.rs`.
pub struct PageParts {
    pub ident: String,
    pub variant: String,
    pub state: bool,
    pub overlays: bool,
    pub code: String,
}

impl PageParts {
    fn has(&self, function: &str) -> bool {
        self.code.contains(&format!("pub fn {function}("))
    }

    fn call(&self, function: &str) -> String {
        let takes_app = self.code.contains(&format!("pub fn {function}(app: App"));
        format!(
            "{}::{function}({})",
            self.ident,
            if takes_app { "app" } else { "" }
        )
    }
}

/// `match self` with an arm for every page that has something to say.
fn arms(
    all: &[PageParts],
    usual: &str,
    arm: impl Fn(&PageParts) -> Option<String>,
) -> Option<String> {
    let mut text = String::new();
    let mut rest = false;
    for page in all {
        match arm(page) {
            Some(value) => text.push_str(&format!("Page::{} => {value},\n", page.variant)),
            None => rest = true,
        }
    }
    if text.is_empty() {
        return None;
    }
    if let (true, "{}", 1) = (rest, usual, text.lines().count()) {
        let arm = text.trim_end().trim_end_matches(',').split_once(" => ");
        return arm.map(|(page, value)| format!("if self == {page} {{\n{value};\n}}\n"));
    }
    if rest {
        text.push_str(&format!("_ => {usual},\n"));
    }
    Some(format!("match self {{\n{text}}}\n"))
}

/// `matches!(self, …)`, or a constant when that is the same for all pages.
fn is_one_of(plan: &Plan<'_>, fits: impl Fn(&studio_model::Page) -> bool) -> String {
    let which: Vec<String> = plan
        .pages
        .iter()
        .filter(|page| fits(page.page))
        .map(|page| format!("Page::{}", page.variant))
        .collect();
    if which.is_empty() {
        "false".into()
    } else if which.len() == plan.pages.len() {
        "true".into()
    } else {
        format!("matches!(self, {})", which.join(" | "))
    }
}

pub fn needs_sign_in(plan: &Plan<'_>) -> bool {
    let closed = |page: &studio_model::Page| page.needs_sign_in || !page.roles.is_empty();
    plan.sign_in().is_some() && plan.project.pages.iter().any(closed)
}

/// A row of tabs with one page in it would only take space.
fn shows_menu(project: &studio_model::Project) -> bool {
    let pages = project.pages.iter().filter(|page| page.in_menu).count();
    match project.navigation {
        Navigation::Sidebar => pages > 0,
        Navigation::Tabs => pages > 1,
        Navigation::None => false,
    }
}

fn has_roles(plan: &Plan<'_>) -> bool {
    plan.project.pages.iter().any(|page| !page.roles.is_empty())
}

pub fn pages(plan: &Plan<'_>, all: &[PageParts]) -> String {
    let mut out = String::from("\n");
    let mut modules: Vec<&str> = all.iter().map(|page| page.ident.as_str()).collect();
    modules.sort_unstable();
    for module in modules {
        out.push_str(&format!("pub mod {module};\n"));
    }
    let variants: Vec<&str> = all.iter().map(|page| page.variant.as_str()).collect();
    out.push_str(&format!(
        "\n/// The pages of the application.\n\
         #[derive(Debug, Clone, Copy, PartialEq, Eq)]\npub enum Page {{\n{},\n}}\n",
        variants.join(",\n")
    ));
    let names: Vec<String> = variants
        .iter()
        .map(|name| format!("Page::{name}"))
        .collect();
    out.push_str(&format!(
        "\nimpl Page {{\npub const ALL: [Self; {}] = [{}];\n",
        variants.len(),
        names.join(", ")
    ));
    let title = |page: &PageParts| {
        let known = plan.pages.iter().find(|p| p.ident == page.ident)?;
        Some(quoted(&known.page.name))
    };
    let mut method = |doc: &str, head: &str, body: Option<String>| {
        if let Some(body) = body {
            let head = if mentions(&body, "app") {
                head.to_string()
            } else {
                head.replace("app: App", "_app: App")
            };
            out.push_str(&format!("\n/// {doc}\npub fn {head} {{\n{body}}}\n"));
        }
    };
    method(
        "The name in the menu.",
        "title(self) -> &'static str",
        arms(all, "\"\"", title),
    );
    if plan.project.navigation == Navigation::Sidebar && shows_menu(plan.project) {
        let icon = |page: &PageParts| {
            let known = plan.pages.iter().find(|p| p.ident == page.ident)?;
            let icon = known.page.icon.as_deref().filter(|icon| !icon.is_empty())?;
            Some(format!("Some({})", icon_name(icon)))
        };
        method(
            "The picture in the menu.",
            "icon(self) -> Option<IconName>",
            arms(all, "None", icon),
        );
    }
    if shows_menu(plan.project) {
        method(
            "Whether the menu has this page.",
            "in_menu(self) -> bool",
            Some(is_one_of(plan, |page| page.in_menu)),
        );
    }
    if needs_sign_in(plan) {
        method(
            "Whether only somebody who signed in may see it.",
            "needs_sign_in(self) -> bool",
            Some(is_one_of(plan, |page| {
                page.needs_sign_in || !page.roles.is_empty()
            })),
        );
    }
    if has_roles(plan) {
        let roles = |page: &PageParts| {
            let known = plan.pages.iter().find(|p| p.ident == page.ident)?;
            let roles: Vec<String> = known.page.roles.iter().map(|role| quoted(role)).collect();
            (!roles.is_empty()).then(|| format!("&[{}]", roles.join(", ")))
        };
        method(
            "Who may see it: one of these roles is enough. Empty means everybody.",
            "roles(self) -> &'static [&'static str]",
            arms(all, "&[]", roles),
        );
    }
    method(
        "What the page shows.",
        "view(self, app: App) -> View",
        arms(all, "", |page| Some(page.call("view"))),
    );
    method(
        "What lies above the page: its dialogs, lists and calendars.",
        "overlays(self, app: App) -> Vec<OverlayBuilder>",
        arms(all, "Vec::new()", |page| {
            page.overlays.then(|| page.call("overlays"))
        }),
    );
    for (name, doc) in [
        (
            "load",
            "Loads the data the page shows, unless it is there already.",
        ),
        ("opened", "Runs every time the page is shown."),
        ("left", "Runs when another page takes its place."),
    ] {
        method(
            doc,
            &format!("{name}(self, app: App)"),
            arms(all, "{}", |page| page.has(name).then(|| page.call(name))),
        );
    }
    out.push_str("}\n");
    let with_state: Vec<&PageParts> = all.iter().filter(|page| page.state).collect();
    if !with_state.is_empty() {
        let fields: String = with_state
            .iter()
            .map(|page| format!("pub {0}: {0}::State,\n", page.ident))
            .collect();
        let starts: String = with_state
            .iter()
            .map(|page| format!("{0}: {0}::State::new(rt),\n", page.ident))
            .collect();
        out.push_str(&format!(
            "\n/// What was entered and chosen on each page.\n#[derive(Clone, Copy)]\n\
             pub struct Pages {{\n{fields}}}\n\nimpl Pages {{\n\
             pub fn new(rt: &Runtime) -> Self {{\nSelf {{\n{starts}}}\n}}\n"
        ));
        if plan.sign_in().is_some() {
            let clear: String = with_state
                .iter()
                .map(|page| format!("self.{}.clear();\n", page.ident))
                .collect();
            out.push_str(&format!(
                "\n/// Forgets everything, because the next person may not see it.\n\
                 pub fn clear(self) {{\n{clear}}}\n"
            ));
        }
        out.push_str("}\n");
    }
    out
}

/// `followed` are the sources that load again by themselves.
pub fn data(plan: &Plan<'_>, followed: &[&str]) -> String {
    let mut out = String::from("\n");
    let mut modules: Vec<&str> = plan
        .sources
        .iter()
        .map(|source| source.ident.as_str())
        .collect();
    modules.sort_unstable();
    for module in modules {
        out.push_str(&format!("pub mod {module};\n"));
    }
    let mut fields = String::new();
    let mut starts = String::new();
    let mut forget = String::new();
    for source in &plan.sources {
        let (ident, row) = (&source.ident, &source.row);
        fields.push_str(&format!("pub {ident}: Source<{ident}::{row}>,\n"));
        starts.push_str(&format!("{ident}: Source::new(rt),\n"));
        if let SourceKind::Sample(_) = source.source.kind {
            fields.push_str(&format!(
                "/// Where the rows of `{ident}` are kept.\npub {ident}_rows: Memory,\n"
            ));
            starts.push_str(&format!(
                "{ident}_rows: Memory::new(rt, {}, include_str!(\"{ident}.json\")),\n",
                quoted(&source.source.key_field)
            ));
        }
        forget.push_str(&match source.source.kind {
            SourceKind::Rest(_) | SourceKind::Database(_) => {
                format!("self.{ident}.forget();\n")
            }
            _ => format!("self.{ident}.select(None);\n"),
        });
    }
    out.push_str(&format!(
        "\n/// The rows that are loaded, and which one is selected.\n#[derive(Clone, Copy)]\n\
         pub struct Data {{\n{fields}}}\n\nimpl Data {{\npub fn new(rt: &Runtime) -> Self {{\n\
         Self {{\n{starts}}}\n}}\n"
    ));
    if plan.sign_in().is_some() {
        out.push_str(&format!(
            "\n/// Forgets what may only be seen by the person who signed in.\n\
             pub fn forget(self) {{\n{forget}}}\n"
        ));
    }
    if !followed.is_empty() {
        let follow: String = followed
            .iter()
            .map(|ident| format!("self.{ident}.follow(app);\n"))
            .collect();
        out.push_str(&format!(
            "\n/// Loads rows again when something they are asked for with has changed.\n\
             pub fn follow(self, app: App) {{\n{follow}}}\n"
        ));
    }
    out.push_str("}\n");
    out
}

fn variable_type(kind: VariableKind) -> &'static str {
    match kind {
        VariableKind::Text | VariableKind::Date => "String",
        VariableKind::Number => "f64",
        VariableKind::YesNo => "bool",
        VariableKind::List | VariableKind::Record => "Value",
    }
}

fn start_value(plan: &Plan<'_>, variable: &VariablePlan, initial: &Value) -> String {
    let initial = match initial {
        Value::Empty | Value::Formula(_) => variable.kind.empty_value(),
        value => value.clone(),
    };
    let code = Env::new(plan).value(&initial, false);
    let code = code.unwrap_or_else(|_| Code::empty());
    match (variable.kind, &initial) {
        (VariableKind::Text | VariableKind::Date, _) => code.string(),
        (_, Value::Empty) => "Value::Empty".into(),
        _ => code.text,
    }
}

pub struct StateParts {
    pub has_pages_state: bool,
    pub opened: bool,
    pub left: bool,
    pub load: bool,
}

/// `state.rs`. `start` is a function that works out a start value.
pub fn state(plan: &Plan<'_>, parts: &StateParts) -> String {
    let project = plan.project;
    let start = plan
        .page(&project.start_page)
        .or(plan.pages.first())
        .map(|page| page.variant.clone())
        .unwrap_or_default();
    let sign_in = plan.sign_in();
    let closed = needs_sign_in(plan);
    let mut fields = String::from(
        "/// Messages, questions and files.\npub ui: Ui,\n\
         /// Where things are kept on this computer.\npub place: Signal<Place>,\n\
         /// The page that is shown.\npub page: Signal<Page>,\n\
         /// The pages before it, for going back.\nhistory: Signal<Vec<Page>>,\n",
    );
    let mut starts = String::from("ui: Ui::new(rt),\n");
    let mut before = String::new();
    if sign_in.is_some() {
        fields.push_str("/// The page to show after signing in.\nwanted: Signal<Option<Page>>,\npub session: Session,\n");
        before.push_str("let session = Session::new(rt, &place, empty_token);\n");
        starts.push_str("session,\n");
    }
    if plan.has_secrets() {
        fields.push_str("pub secrets: Secrets,\n");
        starts.push_str("secrets: Secrets::new(rt, place.live),\n");
    }
    if plan.has_databases() {
        fields.push_str("pub servers: Servers,\n");
        starts.push_str("servers: Servers::new(rt),\n");
    }
    if !plan.variables.is_empty() {
        fields.push_str("pub vars: Variables,\n");
        starts.push_str("vars: Variables::new(rt, &place),\n");
    }
    if !plan.variables.iter().any(|v| v.remember) {
        starts = starts.replace("Variables::new(rt, &place)", "Variables::new(rt)");
    }
    if !plan.sources.is_empty() {
        fields.push_str("pub data: Data,\n");
        starts.push_str("data: Data::new(rt),\n");
    }
    if parts.has_pages_state {
        fields.push_str("pub pages: Pages,\n");
        starts.push_str("pages: Pages::new(rt),\n");
    }
    match (&sign_in, closed) {
        (Some(sign_in), true) => {
            before.push_str(&format!(
                "let start = Page::{start};\n\
                 let closed = start.needs_sign_in() && !session.signed_in();\n"
            ));
            starts.push_str(&format!(
                "page: rt.signal(if closed {{ Page::{} }} else {{ start }}),\n\
                 wanted: rt.signal(closed.then_some(start)),\n",
                sign_in.page
            ));
        }
        (Some(_), false) => starts.push_str(&format!(
            "page: rt.signal(Page::{start}),\nwanted: rt.signal(None),\n"
        )),
        (None, _) => starts.push_str(&format!("page: rt.signal(Page::{start}),\n")),
    }
    starts.push_str("history: rt.signal(Vec::new()),\nplace: rt.signal(place),\n");

    // Start values that are formulas can use the other variables.
    let mut later = String::new();
    let mut functions = String::new();
    for (variable, plan_of) in project.variables.iter().zip(&plan.variables) {
        let Value::Formula(formula) = &variable.initial else {
            continue;
        };
        let env = Env::new(plan);
        let code = env.formula(formula.source()).unwrap_or_else(|why| {
            plan.todo(
                variable.name.as_str(),
                format!("The formula for the start value does not work: {why}"),
            );
            Code::new(
                format!("formula::problem::<Value>({})", quoted(&why)),
                Ty::Val,
            )
            .failing()
        });
        let value = crate::action::for_variable(plan_of.kind, &code);
        let ident = &plan_of.ident;
        let value = if value.contains('?') {
            let app = if mentions(&value, "app") { "app" } else { "" };
            let param = if app.is_empty() { "" } else { "app: App" };
            let body = match value.strip_suffix('?') {
                Some(call) if crate::page::is_plain_call(call) => call.to_string(),
                _ => format!("Ok({value})"),
            };
            functions.push_str(&format!(
                "\n/// `{}`\nfn start_of_{ident}({param}) -> Result<{}> {{\n{body}\n}}\n",
                formula.source().replace(['\n', '`'], " "),
                variable_type(plan_of.kind)
            ));
            format!("start_of_{ident}({app}).unwrap_or_default()")
        } else {
            value
        };
        let set = if plan_of.remember {
            "start_with"
        } else {
            "set"
        };
        later.push_str(&format!("app.vars.{ident}.{set}({value});\n"));
    }
    let make = if later.is_empty() {
        format!("Self {{\n{starts}}}\n")
    } else {
        format!("let app = Self {{\n{starts}}};\n{later}app\n")
    };
    let mut out = format!(
        "\n/// Everything the application remembers while its window is open. It is\n\
         /// small and can be copied, so every page and every event gets its own.\n\
         #[derive(Clone, Copy)]\npub struct App {{\n{fields}}}\n\nimpl App {{\n\
         pub fn new(rt: &Runtime, place: Place) -> Self {{\n{before}{make}}}\n"
    );

    // Pages
    let gate = if closed {
        "self.show(self.open_to(page));\n"
    } else {
        "self.show(page);\n"
    };
    out.push_str(&format!(
        "\n/// Shows a page.\npub fn go(self, page: Page) {{\nlet old = self.page.peek();\n\
         if page != old {{\nself.history.update(|history| history.push(old));\n{gate}}}\n}}\n"
    ));
    if has_roles(plan) {
        out.push_str(
            "\n/// Shows a page that is only for some people.\n\
             pub fn go_if_allowed(self, page: Page) -> Result {\nif !self.may_see(page) {\n\
             let name = page.title();\nreturn Err(Error(format!(\"“{name}” is not open to you.\")));\n}\n\
             self.go(page);\nOk(())\n}\n",
        );
        let may = if closed {
            "let roles = page.roles();\n\
             // Somebody who has not signed in is asked to do that first.\n\
             roles.is_empty() || !self.session.signed_in() || self.session.has_role(roles)\n"
        } else {
            // Without a way to sign in nobody has a role.
            "page.roles().is_empty()\n"
        };
        out.push_str(&format!(
            "\nfn may_see(self, page: Page) -> bool {{\n{may}}}\n"
        ));
    }
    if shows_menu(project) {
        let mut menu = vec!["page.in_menu()".to_string()];
        if closed {
            menu.push("(self.session.signed_in() || !page.needs_sign_in())".into());
        }
        if has_roles(plan) {
            menu.push("self.may_see(page)".into());
        }
        if let Some(sign_in) = &sign_in {
            menu.push(format!(
                "(!self.session.signed_in() || page != Page::{})",
                sign_in.page
            ));
        }
        out.push_str(&format!(
            "\n/// Whether the menu shows a page to this person.\n\
             pub fn has_in_menu(self, page: Page) -> bool {{\n{}\n}}\n",
            menu.join(" && ")
        ));
    }
    let mut fits = Vec::new();
    if let Some(sign_in) = &sign_in {
        // The page for signing in is no place to go back to.
        fits.push(format!("page != Page::{}", sign_in.page));
    }
    if has_roles(plan) {
        fits.push("self.may_see(page)".into());
    }
    let gate = if closed {
        "self.show(self.open_to(page));\n"
    } else {
        "self.show(page);\n"
    };
    if fits.is_empty() {
        out.push_str(&format!(
            "\n/// Shows the page that was open before.\npub fn go_back(self) {{\n\
             if let Some(page) = self.history.update(Vec::pop) {{\n{gate}}}\n}}\n"
        ));
    } else {
        out.push_str(&format!(
            "\n/// Shows the page that was open before, if this person may see it.\n\
             pub fn go_back(self) {{\nlet page = self.history.update(|history| {{\n\
             history.retain(|page| self.may_return_to(*page));\nhistory.pop()\n}});\n\
             if let Some(page) = page {{\n{gate}}}\n}}\n\n\
             fn may_return_to(self, page: Page) -> bool {{\n{}\n}}\n",
            fits.join(" && ")
        ));
    }
    if let (Some(sign_in), true) = (&sign_in, closed) {
        out.push_str(&format!(
            "\n/// The page, or the one to sign in on when it is closed until then.\n\
             fn open_to(self, page: Page) -> Page {{\n\
             if page.needs_sign_in() && !self.session.signed_in() {{\n\
             self.wanted.set(Some(page));\nreturn Page::{};\n}}\npage\n}}\n",
            sign_in.page
        ));
    }
    let left = if parts.left {
        "self.page.peek().left(self);\n"
    } else {
        ""
    };
    let opened = if parts.opened {
        "page.opened(self);\n"
    } else {
        ""
    };
    out.push_str(&format!(
        "\nfn show(self, page: Page) {{\n{left}self.page.set(page);\n{opened}}}\n"
    ));

    // Signing in
    if let Some(sign_in) = &sign_in {
        let settings = sign_in.settings;
        let module = &plan.sources[sign_in.source].ident;
        let reload = if parts.load {
            "match self.wanted.replace(None) {\nSome(page) => self.show(page),\n\
             None => self.page.peek().load(self),\n}\n"
        } else {
            "if let Some(page) = self.wanted.replace(None) {\nself.show(page);\n}\n"
        };
        let mut token = format!(
            "SignInToken::new({}, {})",
            quoted(settings.header.trim()),
            quoted(&settings.prefix)
        );
        let call = sign_in
            .function
            .as_ref()
            .map(|function| format!("crate::data::{module}::{function}(self, input).await"));
        let (doc, input, work) = match &settings.oauth {
            Some(oauth) => {
                token.push_str(".renewed_at(SIGN_IN.token, SIGN_IN.client)");
                let port = oauth
                    .port
                    .map_or("None".into(), |port| format!("Some({port})"));
                functions.push_str(&format!(
                    "\n/// How people sign in, in the browser.\nconst SIGN_IN: OAuth = OAuth {{\n\
                     page: {},\ntoken: {},\nclient: {},\nscopes: {},\nport: {port},\n}};\n",
                    quoted(oauth.authorize_url.trim()),
                    quoted(oauth.token_url.trim()),
                    quoted(oauth.client_id.trim()),
                    quoted(oauth.scopes.trim()),
                ));
                let answer = match &call {
                    Some(call) => format!(
                        "// The person is asked for with the new token.\n\
                         self.session.entering(Some(token.clone()));\nlet answer = {call};\n\
                         self.session.entering(None);\nlet answer = answer?;\n"
                    ),
                    None => "let answer = Value::Empty;\n".to_string(),
                };
                (
                    "Signs in with the browser, and gives the\n/// person.",
                    if call.is_some() { "input" } else { "_input" },
                    format!(
                        "let token = Arc::new(empty_token());\n\
                         SIGN_IN.sign_in(self, token.clone()).await?;\n{answer}\
                         if !self.session.sign_in_with(token, &answer, &places, stay)? {{\n"
                    ),
                )
            }
            None => (
                "Asks the web service to sign in with what was entered, and gives the\n/// person.",
                "input",
                format!(
                    "let answer = {}?;\nif !self.session.sign_in(&answer, &places, stay)? {{\n",
                    call.unwrap_or_default()
                ),
            ),
        };
        functions.push_str(&format!(
            "\n/// How the token of the person is sent.\nfn empty_token() -> SignInToken {{\n{token}\n}}\n"
        ));
        out.push_str(&format!(
            "\n/// {doc} `stay` keeps them signed in on this computer.\n\
             pub async fn sign_in(self, {input}: Value, stay: bool) -> Result<Value> {{\n\
             let places = Places {{\ntoken: {},\nuser: {},\nroles: {},\n}};\n\
             {work}\
             self.ui.tell(ToastTone::Warning, \"You will have to sign in again next time.\");\n}}\n\
             self.data.forget();\n{reload}Ok(self.session.person())\n}}\n",
            quoted(&settings.token_path),
            quoted(&settings.user_path),
            quoted(&settings.roles_path),
        ));
        let clear = if parts.has_pages_state {
            "self.pages.clear();\n"
        } else {
            ""
        };
        out.push_str(&format!(
            "\npub fn sign_out(self) {{\nself.session.sign_out();\nself.data.forget();\n{clear}\
             self.history.set(Vec::new());\nself.wanted.set(None);\nself.show(Page::{});\n}}\n\
             \n/// Adds who is signed in to a request. Only for the web service people sign\n\
             /// in to: nobody else may see the token.\n\
             pub fn authorized(self, request: Request) -> Request {{\n\
             match self.session.token() {{\n\
             Some(token) => request.token(token, Self::token_changed),\n\
             None => request,\n}}\n}}\n\
             \n/// The web service renewed the token, or no longer accepts it.\n\
             fn token_changed(self, token: &Arc<SignInToken>, refused: bool) {{\n\
             if !self.session.has(token) {{\n\
             // Somebody else has signed in meanwhile.\nreturn;\n}}\n\
             if refused {{\n\
             let page = self.page.peek();\nself.sign_out();\nself.wanted.set(Some(page));\n\
             let message = \"Your sign-in has expired. Sign in again to continue.\";\n\
             self.ui.tell(ToastTone::Warning, message);\n}} else {{\n\
             self.session.keep();\n}}\n}}\n",
            sign_in.page,
        ));
    }
    out.push_str("}\n");
    out.push_str(&functions);

    if !plan.variables.is_empty() {
        let any_kept = plan.variables.iter().any(|variable| variable.remember);
        let mut fields = String::new();
        let mut starts = String::new();
        for (variable, own) in project.variables.iter().zip(&plan.variables) {
            let ty = variable_type(own.kind);
            let start = start_value(plan, own, &variable.initial);
            let ident = &own.ident;
            if own.remember {
                let read = match own.kind {
                    VariableKind::Number => "|value| formula::number(value).unwrap_or_default()",
                    VariableKind::YesNo => "formula::truthy",
                    VariableKind::Text | VariableKind::Date => "|value| value.to_string()",
                    _ => "|value| value",
                };
                fields.push_str(&format!("pub {ident}: Remembered<{ty}>,\n"));
                starts.push_str(&format!(
                    "{ident}: Remembered::new(rt, shelf, {}, {read}, {start}),\n",
                    quoted(&own.name)
                ));
            } else {
                fields.push_str(&format!("pub {ident}: Signal<{ty}>,\n"));
                starts.push_str(&format!("{ident}: rt.signal({start}),\n"));
            }
        }
        let (place, shelf) = if any_kept {
            (", place: &Place", "let shelf = Shelf::open(rt, place);\n")
        } else {
            ("", "")
        };
        out.push_str(&format!(
            "\n/// The variables of the application.\n#[derive(Clone, Copy)]\n\
             pub struct Variables {{\n{fields}}}\n\nimpl Variables {{\n\
             fn new(rt: &Runtime{place}) -> Self {{\n{shelf}Self {{\n{starts}}}\n}}\n}}\n"
        ));
    }
    out
}

pub struct AppParts {
    pub icon: Option<String>,
    pub overlays: bool,
    pub opened: bool,
    /// Some rows are loaded again by themselves.
    pub follows: bool,
}

/// `app.rs`: the window and its menu.
pub fn app(plan: &Plan<'_>, parts: &AppParts) -> String {
    let project = plan.project;
    let window = &project.window;
    let title = match &window.title {
        Some(title) if !title.trim().is_empty() => title,
        _ => &project.name,
    };
    let mut chain = format!(
        "app({}).size({}, {}).min_size({}, {})",
        quoted(title),
        number(window.width),
        number(window.height),
        number(window.min_width),
        number(window.min_height)
    );
    chain.push_str(match project.theme.preset {
        Preset::Cupertino => ".preset(Preset::Cupertino)",
        Preset::Tailwind => ".preset(Preset::Tailwind)",
    });
    chain.push_str(match project.theme.appearance {
        Appearance::System => "",
        Appearance::Light => ".appearance(Appearance::Light)",
        Appearance::Dark => ".appearance(Appearance::Dark)",
    });
    let accent = project.theme.accent.as_deref();
    if let Some(Paint::Raw(color)) = accent.and_then(paint) {
        chain.push_str(&format!(".accent({color})"));
    }
    if let Some(icon) = &parts.icon {
        chain.push_str(&format!(
            ".icon(include_bytes!({}))",
            quoted(&format!("../{icon}"))
        ));
    }
    if project.navigation == Navigation::Sidebar {
        chain.push_str(".merged_title_bar()");
    }
    if !window.resizable {
        chain.push_str(".window(|window| window.resizable(false))");
    }
    chain.push_str(
        ".theme_file(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/theme.silka\"))\
         .provide(move |rt| App::new(rt, place))",
    );
    let first = if parts.opened {
        "app.page.peek().opened(app);\ncustom::window_opened(app);\n"
    } else {
        "custom::window_opened(app);\n"
    };
    let follow = if parts.follows {
        "app.data.follow(app);\n"
    } else {
        ""
    };
    // A component for each page, so that a page starts at its top.
    let body = "component(page.title(), move |_| page.view(app))";
    let above = if parts.overlays {
        "page.overlays(app).into_iter().chain(app.ui.overlays())"
    } else {
        "app.ui.overlays()"
    };
    let (window_code, menu) = match project.navigation {
        Navigation::Sidebar if shows_menu(project) => (
            format!(
                "let mut window = scaffold(cx, page.title()).sidebar(menu(app)).body({body});\n"
            ),
            sidebar(plan, title),
        ),
        Navigation::Sidebar => (
            format!("let mut window = scaffold(cx, {}).body({body});\n", quoted(title)),
            String::new(),
        ),
        Navigation::Tabs if shows_menu(project) => (
            format!(
                "let content = column([menu(app), divider().into(), expanded({body}).into()])\
                 .cross(CrossAlign::Stretch).background(active_theme().color.background);\n\
                 let mut window = overlay_layer(content);\n"
            ),
            "\n/// The pages, next to each other at the top of the window.\n\
             fn menu(app: App) -> View {\n\
             let pages: Vec<Page> = Page::ALL.into_iter().filter(|page| app.has_in_menu(*page)).collect();\n\
             let current = app.page.get();\n\
             let selected = pages.iter().position(|page| *page == current);\n\
             let bar = tabs(pages.iter().map(|page| tab(page.title()))).segmented().label(\"Pages\")\
             .selected(selected.unwrap_or(usize::MAX)).on_select(move |index| {\n\
             if let Some(page) = pages.get(index) {\napp.go(*page);\n}\n});\n\
             div().flex_row().justify_center().px_4().py_2().child(bar).into()\n}\n"
                .to_string(),
        ),
        _ => (
            format!(
                "let content = stack([{body}]).expand().background(active_theme().color.background);\n\
                 let mut window = overlay_layer(content);\n"
            ),
            String::new(),
        ),
    };
    format!(
        "\n/// Tells this application from others: for the folder with its data and for\n\
         /// the keychain. Changing it starts with an empty folder.\n\
         pub const ID: &str = {};\n\
         /// Written before amounts of money.\npub const CURRENCY: &str = {};\n\
         \n/// The window with its settings. `place` is where it keeps its data.\n\
         pub fn window(place: Place) -> silka::App {{\n{chain}\n}}\n\
         \n/// What the window shows.\npub fn view(cx: &BuildCtx) -> View {{\n\
         let app: App = cx.expect_env();\nif app.ui.connect(cx) {{\n{first}}}\n{follow}\
         let page = app.page.get();\n{window_code}\
         for overlay in {above} {{\nwindow = window.overlay(overlay);\n}}\nwindow.into()\n}}\n{menu}",
        quoted(&project.id),
        quoted(&project.currency),
    )
}

fn sidebar(plan: &Plan<'_>, title: &str) -> String {
    let icons = plan.pages.iter().any(|page| {
        page.page
            .icon
            .as_deref()
            .is_some_and(|icon| !icon.is_empty())
    });
    let icon = if icons {
        "if let Some(icon) = page.icon() {\nmenu = menu.icon(icon);\n}\n"
    } else {
        ""
    };
    format!(
        "\nfn menu(app: App) -> silka::Navigation<Page> {{\n\
         let mut menu = navigation(app.page).heading({}).label(\"Pages\").on_select(move |page| app.go(page));\n\
         for page in Page::ALL.into_iter().filter(|page| app.has_in_menu(*page)) {{\n\
         menu = menu.item(page, page.title());\n{icon}}}\nmenu\n}}\n",
        quoted(title)
    )
}

pub const CUSTOM: &str = "\
//! Your own functions. The export never changes this file.
//!
//! Every page and every event has an `App`, so a function that takes one can
//! read and change everything: `app.vars`, `app.data`, `app.pages`, `app.go(…)`.

use crate::state::App;

/// Runs once, when the window is about to be shown.
pub fn window_opened(_app: App) {}
";

/// Looks at every page without a window.
pub fn tests(krate: &str) -> String {
    format!(
        "\nuse {krate}::app;\nuse {krate}::kit::place::Place;\nuse {krate}::pages::Page;\n\
         use {krate}::state::App;\n\
         \n/// Opens every page without a window, and without asking a web service.\n\
         #[test]\nfn every_page_opens() {{\nlet place = Place::for_test(\"pages\");\n\
         let mut window = app::window(place).test(app::view).size(1100.0, 760.0);\n\
         window.advance(5);\nlet app: App = window.ui().env().expect(\"the window provides it\");\n\
         for page in Page::ALL {{\napp.page.set(page);\nwindow.advance(30);\n\
         assert!(!window.access_tree().is_empty(), \"{{page:?}} shows nothing\");\n}}\n}}\n"
    )
}

pub struct CargoParts<'a> {
    pub package: &'a str,
    pub version: &'a str,
    pub description: &'a str,
    pub silka: &'a SilkaSource,
    pub rest: bool,
    pub table: bool,
    /// Signing in with the browser.
    pub browser: bool,
    pub database: bool,
}

pub fn cargo(parts: &CargoParts<'_>) -> String {
    let silka = |features: &str| {
        let toml = |text: &str| quoted(text);
        let source = match parts.silka {
            SilkaSource::Version(version) if features.is_empty() => {
                return format!("silka = {}\n", toml(version))
            }
            SilkaSource::Version(version) => format!("version = {}", toml(version)),
            SilkaSource::Path(path) => format!("path = {}", toml(&path.display().to_string())),
            SilkaSource::Git { url, rev } => format!("git = {}, rev = {}", toml(url), toml(rev)),
        };
        format!("silka = {{ {source}{features} }}\n")
    };
    let mut out = format!(
        "# Made by Silka Studio. The next export replaces this file, unless you change it.\n\n[package]\nname = {}\nversion = {}\nedition = \"2021\"\ndescription = {}\npublish = false\n\n\
         [dependencies]\n",
        quoted(parts.package),
        quoted(parts.version),
        quoted(parts.description),
    );
    out.push_str("# Today's date, and reading the dates people enter.\nchrono = { version = \"0.4\", default-features = false, features = [\"clock\", \"std\"] }\n");
    if parts.table {
        out.push_str("# The tables on this computer. SQLite itself is compiled in.\nrusqlite = { version = \"0.37\", features = [\"bundled\"] }\n");
    }
    out.push_str("serde_json = \"1\"\n");
    out.push_str(&silka(""));
    if parts.rest {
        out.push_str("# Requests to web services, with the certificates this computer trusts.\n");
        out.push_str(&kit::dependency("ureq"));
    }
    if parts.browser {
        out.push_str(
            "# Random numbers and checksums, for signing in with the browser.\naws-lc-rs = \"1\"\n",
        );
    }
    if parts.database {
        out.push_str(
            "# Database servers. All of it is written in Rust, with encrypted connections.\n",
        );
        for name in kit::DATABASE_CRATES {
            out.push_str(&kit::dependency(name));
        }
    }
    out.push_str("\n[dev-dependencies]\n# Adds `App::test`, which clicks and types without opening a window.\n");
    out.push_str(&silka(", features = [\"testing\"]"));
    out.push_str(
        "\n# Dependencies are compiled once, so optimising them costs one slow build and\n\
         # makes every debug run of the window smooth.\n[profile.dev.package.\"*\"]\nopt-level = 2\n\
         debug = false\n\n[profile.release]\nlto = \"thin\"\ncodegen-units = 1\nstrip = true\n",
    );
    out
}

pub const THEME: &str = "\
# Made by Silka Studio. The next export replaces this file, unless you change it.

# Theme overrides. Edit and save this file while the app runs (`cargo run`) and
# the window follows. Remove the `#` to try one:

# color.accent = #7C3AED
# radius.md = 10
# space.unit = 4
# font.body.size = 14
";

pub const GITIGNORE: &str = "# Made by Silka Studio. The next export replaces this file, unless you change it.\n/target\n.DS_Store\n";

pub fn readme(plan: &Plan<'_>, files: &[(String, String)]) -> String {
    let project = plan.project;
    let mut out = format!(
        "# {}\n\nA desktop application, exported from Silka Studio as a Rust project that uses \
         [silka](https://github.com/advancedynamic/silka).\n\n```bash\ncargo run\ncargo test\n\
         cargo build --release\n```\n\n## Where things are\n\n| File | What is in it |\n| --- | --- |\n",
        project.name.replace('\n', " ")
    );
    for (file, what) in files {
        out.push_str(&format!("| `{file}` | {} |\n", what.replace('|', "\\|")));
    }
    out.push_str(
        "\n## Exporting again\n\nWrite your own functions in `src/custom.rs`: the export creates that \
         file once and never\nchanges it. The other files are written again by every export. When you \
         have changed one of\nthem, the export leaves it as it is and says so; `.silka-export` is how \
         it knows.\n",
    );
    let todos = plan.todos.borrow();
    if !todos.is_empty() {
        out.push_str("\n## Left to do\n\nThe export could not translate everything:\n\n");
        for todo in todos.iter() {
            out.push_str(&format!(
                "- {}: {}\n",
                todo.place,
                todo.message.replace('\n', " ")
            ));
        }
    }
    out
}

/// The head of a generated file: what is in it.
pub fn head(what: &str) -> String {
    comment("//!", what)
}
