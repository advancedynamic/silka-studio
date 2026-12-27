//! One module for each data source: the type of its rows, and where they are.

use studio_model::formula::{parse_template, TemplatePart};
use studio_model::source::{exposed_secrets, is_table_name};
use studio_model::{
    origin, BodyKind, DataSource, DatabaseEngine, DatabaseQuery, DatabaseSource, DatabaseUser,
    Encryption, Header, HeaderValue, Method, Operation, Pagination, Purpose, QueryItem, RestSource,
    SourceKind, Value, VariableKind,
};

use crate::code::{quoted, Code, Ty};
use crate::lower::Env;
use crate::page::{comment, mentions};
use crate::plan::{Plan, SourcePlan};

/// The code of a module, and the rows that belong next to it as JSON.
pub struct DataCode {
    pub code: String,
    pub json: Option<String>,
    /// Files of the project the module needs, and what they are.
    pub assets: Vec<(String, &'static str)>,
}

struct Writer<'a> {
    plan: &'a Plan<'a>,
    source: &'a SourcePlan<'a>,
}

pub fn module<'a>(plan: &'a Plan<'a>, source: &'a SourcePlan<'a>) -> DataCode {
    let writer = Writer { plan, source };
    let mut assets = Vec::new();
    let (head, functions, json) = match &source.source.kind {
        SourceKind::Rest(rest) => {
            let (head, functions) = writer.rest(rest);
            (head, functions, None)
        }
        SourceKind::Table(table) => {
            let (head, functions) = writer.table(&table.table);
            (head, functions, None)
        }
        SourceKind::Database(base) => {
            if let Encryption::ServerCertificate(file) = &base.encryption {
                assets.push((file.clone(), "The certificate"));
            }
            let (head, functions) = writer.database(base);
            (head, functions, None)
        }
        SourceKind::Sample(_) => {
            let (functions, json) = writer.sample();
            (String::new(), functions, Some(json))
        }
    };
    let (mut row_functions, others) = functions;
    let used = used(plan, &format!("{row_functions}{others}"), &row_functions);
    if !used.is_empty() {
        row_functions = format!(
            "\nfn used(app: App) -> Vec<Value> {{\nvec![{}]\n}}\n{row_functions}",
            used.join(", ")
        );
    }
    let code = format!(
        "\n{head}{}\nimpl Row for {} {{\nconst KEY: &'static str = {};\n\
         fn key(&self) -> Value {{\n{}\n}}\n{row_functions}}}\n{others}",
        writer.row_type(),
        source.row,
        quoted(&source.source.key_field),
        writer.key(),
    );
    DataCode { code, json, assets }
}

impl<'a> Writer<'a> {
    fn report(&self, message: &str) -> String {
        self.plan.todo(self.source.source.name.as_str(), message)
    }

    fn row_type(&self) -> String {
        let name = &self.source.row;
        let fields = self.source.fields.borrow();
        let mut members = String::new();
        let mut read = String::new();
        let mut write = String::new();
        for field in fields.iter() {
            let ident = &field.ident;
            let key = quoted(&field.name);
            members.push_str(&format!("pub {ident}: {},\n", field.ty.name()));
            let reader = match field.ty {
                Ty::Str => "text",
                Ty::OptNum => "number",
                Ty::OptInt => "whole",
                Ty::OptBool => "yes_or_no",
                _ => "field",
            };
            read.push_str(&format!("{ident}: fields.{reader}({key}),\n"));
            let borrow = if field.ty.is_copy() { "" } else { "&" };
            // Nobody declared this one, so a row may not have it.
            let declared = self
                .source
                .source
                .fields
                .iter()
                .any(|known| known.name == field.name);
            let with = if declared { "with" } else { "with_some" };
            write.push_str(&format!(".{with}({key}, {borrow}self.{ident})"));
        }
        let title = &self.source.source.name;
        let doc = comment("///", &format!("One row of `{title}`."));
        format!(
            "{doc}#[derive(Debug, Clone, Default, PartialEq)]\npub struct {name} {{\n{members}}}\n\n\
             impl Fields for {name} {{\nfn read(fields: &Value) -> Self {{\nSelf {{\n{read}}}\n}}\n\n\
             fn write(&self) -> Value {{\nValue::record(){write}\n}}\n}}\n"
        )
    }

    fn key(&self) -> String {
        let key = self.source.key();
        let code = Code::place(format!("self.{}", key.ident), key.ty);
        code.value()
    }

    // A table in the database

    fn table(&self, table: &str) -> (String, (String, String)) {
        let source = self.source.source;
        let mut columns = String::new();
        let mut required = Vec::new();
        for field in &source.fields {
            if !is_table_name(&field.name) {
                self.report(&format!("“{}” cannot be the name of a column.", field.name));
                continue;
            }
            let kind = match field.kind {
                VariableKind::Text | VariableKind::Date => "Text",
                VariableKind::Number => "Number",
                VariableKind::YesNo => "YesNo",
                VariableKind::List | VariableKind::Record => "Json",
            };
            columns.push_str(&format!("({}, Kind::{kind}),\n", quoted(&field.name)));
            if field.required {
                required.push(quoted(&field.name));
            }
        }
        let name = if is_table_name(table) {
            table
        } else {
            self.report(&format!("“{table}” cannot be the name of a table."));
            &self.source.ident
        };
        let head = format!(
            "const TABLE: Table = Table {{\nname: {},\nkey: {},\ncolumns: &[{columns}],\n\
             required: &[{}],\n}};\n\n",
            quoted(name),
            quoted(&source.key_field),
            required.join(", ")
        );
        let work = |start: &str, call: &str| {
            format!(
                "\nasync fn {start} {{\nlet file = app.place.peek().database();\n\
                 app.ui.background(move || TABLE.{call}).await\n}}\n"
            )
        };
        let functions = [
            work("list(app: App) -> Result<Vec<Value>>", "list(&file)"),
            work(
                "create(app: App, record: Value) -> Result<Value>",
                "create(&file, &record)",
            ),
            work(
                "update(app: App, key: Value, changes: Value) -> Result<Value>",
                "update(&file, &key, &changes)",
            ),
            work(
                "delete(app: App, key: Value) -> Result",
                "delete(&file, &key)",
            ),
        ];
        (head, (functions.concat(), String::new()))
    }

    // A table or a query of a database server

    fn database(&self, base: &DatabaseSource) -> (String, (String, String)) {
        let source = self.source.source;
        let user = match &base.user {
            DatabaseUser::Fixed(user) => user.trim(),
            DatabaseUser::AskEachPerson => "",
        };
        let protection = match &base.encryption {
            Encryption::Verified => "Protection::Trusted".to_string(),
            Encryption::Off => "Protection::Open".to_string(),
            Encryption::ServerCertificate(file) => format!(
                "Protection::Certificate(include_bytes!({}))",
                quoted(&format!("../../{file}"))
            ),
        };
        let engine = match base.engine {
            DatabaseEngine::Postgres => "Postgres",
            DatabaseEngine::MySql => "MySql",
            DatabaseEngine::SqlServer => "SqlServer",
        };
        let host = base.host.trim();
        let database = base.database.trim();
        let mut head = format!(
            "const SERVER: Server = Server {{\nengine: Engine::{engine},\nhost: {},\nport: {},\n\
             database: {},\nuser: {},\npassword: {},\ntitle: {},\nprotection: {protection},\n}};\n\n",
            quoted(host.trim_start_matches('[').trim_end_matches(']')),
            base.port_or_usual(),
            quoted(database),
            quoted(user),
            quoted(base.password.trim()),
            quoted(&format!("the database {database} on {host}")),
        );
        let mut functions = String::new();
        let mut others = String::new();
        if !base.table.trim().is_empty() {
            head.push_str(&format!(
                "const TABLE: TableName = TableName {{\nschema: {},\nname: {},\nkey: {},\n}};\n\n",
                quoted(base.schema.trim()),
                quoted(&base.table),
                quoted(&source.key_field)
            ));
            functions.push_str(
                "\nasync fn list(app: App) -> Result<Vec<Value>> {\n\
                 SERVER.list(app, TABLE).await\n}\n",
            );
            if !base.read_only {
                let others = self.others(base);
                let work = |start: &str, call: &str| match others.is_empty() {
                    true => format!("\nasync fn {start} {{\n{call}.await\n}}\n"),
                    false => format!(
                        "\nasync fn {start} {{\nlet result = {call}.await?;\n{others}\
                         Ok(result)\n}}\n"
                    ),
                };
                functions.push_str(&work(
                    "create(app: App, record: Value) -> Result<Value>",
                    "SERVER.create(app, TABLE, record)",
                ));
                if !source.key_field.is_empty() {
                    functions.push_str(&work(
                        "update(app: App, key: Value, changes: Value) -> Result<Value>",
                        "SERVER.update(app, TABLE, key, changes)",
                    ));
                    let delete = work(
                        "delete(app: App, key: Value) -> Result",
                        "SERVER.delete(app, TABLE, key)",
                    );
                    functions.push_str(
                        &delete
                            .replace("let result = ", "")
                            .replace("Ok(result)", "Ok(())"),
                    );
                }
            }
        } else if let Some(query) = base.list_query() {
            let env = Env {
                input: Some(Code::new("Value::record()", Ty::Rec)),
                ..Env::new(self.plan)
            };
            functions.push_str(&format!(
                "\nasync fn list(app: App) -> Result<Vec<Value>> {{\n{}\
                 SERVER.query(app, SQL, values).await\n}}\n",
                self.values(&env, query)
            ));
        } else {
            functions.push_str(&format!(
                "\nasync fn list(_app: App) -> Result<Vec<Value>> {{\nformula::problem({})\n}}\n",
                quoted("There is no table and no query that gives the rows.")
            ));
        }
        let list = base.list_query();
        for query in &base.queries {
            let listing = list.is_some_and(|list| std::ptr::eq(list, query));
            if !listing || self.plan.is_called(self.source, &query.name) {
                others.push_str(&self.query(base, query));
            }
        }
        (head, (functions, others))
    }

    /// The SQL and the values of a query, as statements.
    fn values(&self, env: &Env<'a>, query: &DatabaseQuery) -> String {
        let mut values = String::new();
        for parameter in &query.parameters {
            let value = self.lowered(env.value(&parameter.value, true), &query.name);
            values.push_str(&format!(
                "({}.into(), {}),\n",
                quoted(&parameter.name),
                value.value()
            ));
        }
        let sql = quoted(&query.sql);
        format!("const SQL: &str = {sql};\nlet values = vec![{values}];\n").replace("), \n", "),\n")
    }

    fn query(&self, base: &DatabaseSource, query: &DatabaseQuery) -> String {
        let name = &self.source.operations[&query.name];
        let env = Env {
            input: Some(Code::place("input", Ty::Rec)),
            ..Env::new(self.plan)
        };
        let values = self.values(&env, query);
        let title = query.name.replace(['\n', '\r'], " ");
        let doc = comment("///", &title);
        let changes = query.changes_data && !base.read_only;
        let end = if query.changes_data && base.read_only {
            // The settings say that this application only reads.
            format!(
                "formula::problem({})",
                quoted("This database can only be read.")
            )
        } else if changes {
            let own = format!("app.data.{}.refresh(app).await;\n", self.source.ident);
            format!(
                "let result = SERVER.change(app, SQL, values).await?;\n{own}{}Ok(result)",
                self.others(base)
            )
        } else {
            "Ok(SERVER.query(app, SQL, values).await?.into())".to_string()
        };
        if query.changes_data && base.read_only {
            return format!(
                "\n{doc}pub async fn {name}(_app: App, _input: Value) -> Result<Value> {{\n{end}\n}}\n"
            );
        }
        let input = if mentions(&values, "input") {
            "input"
        } else {
            "_input"
        };
        format!(
            "\n{doc}pub async fn {name}(app: App, {input}: Value) -> Result<Value> {{\n{values}{end}\n}}\n"
        )
    }

    /// Loads the other tables of the same database again: a change may have
    /// touched them as well.
    fn others(&self, base: &DatabaseSource) -> String {
        self.plan
            .sources
            .iter()
            .filter(|other| !std::ptr::eq(*other, self.source))
            .filter(|other| {
                matches!(&other.source.kind, SourceKind::Database(other)
                    if other.address() == base.address())
            })
            .map(|other| format!("app.data.{}.refresh(app).await;\n", other.ident))
            .collect()
    }

    // Rows that are part of the project

    fn sample(&self) -> ((String, String), String) {
        let ident = &self.source.ident;
        let memory = format!("app.data.{ident}_rows");
        let functions = format!(
            "\nasync fn list(app: App) -> Result<Vec<Value>> {{\nOk({memory}.list())\n}}\n\
             \nasync fn create(app: App, record: Value) -> Result<Value> {{\n\
             Ok({memory}.create(record))\n}}\n\
             \nasync fn update(app: App, key: Value, changes: Value) -> Result<Value> {{\n\
             {memory}.update(&key, changes)\n}}\n\
             \nasync fn delete(app: App, key: Value) -> Result {{\n{memory}.delete(&key)\n}}\n"
        );
        let SourceKind::Sample(sample) = &self.source.source.kind else {
            return ((functions, String::new()), "[]\n".into());
        };
        let rows: Vec<serde_json::Value> = sample
            .rows
            .iter()
            .map(|row| {
                let mut row = row.clone();
                for (name, value) in &mut row {
                    if crate::plan::is_secret(name, value) {
                        self.report(&format!(
                            "The field “{name}” holds a secret. The export leaves it empty."
                        ));
                        *value = Value::text("");
                    }
                }
                Value::Record(row).to_json()
            })
            .collect();
        // One row on a line, so that a change is easy to see.
        let lines: Vec<String> = rows.iter().map(|row| format!("  {row}")).collect();
        let json = match lines.is_empty() {
            true => "[]\n".to_string(),
            false => format!("[\n{}\n]\n", lines.join(",\n")),
        };
        ((functions, String::new()), json)
    }

    // A web service

    fn rest(&self, rest: &RestSource) -> (String, (String, String)) {
        let base = self.base(rest);
        let head = format!("const BASE: &str = {};\n\n", quoted(&base));
        let mut others = String::new();
        let list = rest.operation_for(Purpose::List);
        for operation in &rest.operations {
            let listing = list.is_some_and(|list| std::ptr::eq(list, operation));
            if !listing || self.plan.is_called(self.source, &operation.name) {
                others.push_str(&self.operation(rest, operation));
            }
        }
        let mut functions = match list {
            Some(list) => self.list(rest, list),
            None => {
                let what = "There is no operation that lists the rows.";
                format!(
                    "\nasync fn list(_app: App) -> Result<Vec<Value>> {{\n\
                     formula::problem({})\n}}\n",
                    quoted(what)
                )
            }
        };
        let key = quoted(&self.source.source.key_field);
        for (purpose, start, call, gives) in [
            (
                Purpose::Create,
                "create(app: App, record: Value) -> Result<Value>",
                "record".to_string(),
                "",
            ),
            (
                Purpose::Update,
                "update(app: App, key: Value, changes: Value) -> Result<Value>",
                format!("changes.with({key}, key)"),
                "",
            ),
            (
                Purpose::Delete,
                "delete(app: App, key: Value) -> Result",
                format!("Value::record().with({key}, key)"),
                "?;\nOk(())",
            ),
        ] {
            let operation = rest.operation_for(purpose);
            let name = operation.and_then(|op| self.source.operations.get(&op.name));
            if let Some(name) = name {
                functions.push_str(&format!(
                    "\nasync fn {start} {{\n{name}(app, {call}).await{gives}\n}}\n"
                ));
            }
        }
        others.push_str(&self.headers(rest));
        (head, (functions, others))
    }

    /// The address without anything that must stay secret.
    fn base(&self, rest: &RestSource) -> String {
        let alone = RestSource {
            base_url: rest.base_url.clone(),
            ..RestSource::default()
        };
        if !is_exposed(alone) {
            return rest.base_url.trim().to_string();
        }
        self.report("The address holds a secret. The export leaves it out.");
        let address = rest.base_url.trim();
        let (scheme, rest) = address.split_once("://").unwrap_or(("https", address));
        let rest = rest.split(['?', '#']).next().unwrap_or_default();
        let end = rest.find('/').unwrap_or(rest.len());
        let host = rest[..end].rsplit('@').next().unwrap_or_default();
        format!("{scheme}://{host}{}", &rest[end..])
    }

    /// `Some` with what to put around a request, when there is anything.
    fn needs_headers(&self, rest: &RestSource) -> bool {
        !rest.headers.is_empty()
    }

    fn takes_token(&self, rest: &RestSource) -> bool {
        let Some(sign_in) = self.plan.sign_in() else {
            return false;
        };
        let SourceKind::Rest(own) = &self.plan.sources[sign_in.source].source.kind else {
            return false;
        };
        let own = origin(&own.base_url);
        own.is_some() && own == origin(&rest.base_url)
    }

    fn is_sign_in(&self, operation: &Operation) -> bool {
        self.plan.sign_in().is_some_and(|sign_in| {
            std::ptr::eq(&self.plan.sources[sign_in.source], self.source)
                && sign_in.settings.operation == operation.name
        })
    }

    fn list(&self, rest: &RestSource, operation: &Operation) -> String {
        let env = Env {
            input: Some(Code::new("Value::record()", Ty::Rec)),
            ..Env::new(self.plan)
        };
        let (before, request) = self.request(&env, rest, operation);
        let parts = match &operation.pagination {
            Pagination::None => "Parts::One".to_string(),
            Pagination::Page {
                page_param,
                size_param,
                size,
                first,
                ..
            } => format!(
                "Parts::Page {{\npage: {},\nsize_name: {},\nsize: {size},\nfirst: {first},\n}}",
                quoted(page_param),
                quoted(size_param)
            ),
            Pagination::Offset {
                offset_param,
                limit_param,
                limit,
                ..
            } => format!(
                "Parts::Offset {{\noffset: {},\nlimit_name: {},\nlimit: {limit},\n}}",
                quoted(offset_param),
                quoted(limit_param)
            ),
            Pagination::Cursor {
                cursor_param,
                next_path,
                ..
            } => format!(
                "Parts::Cursor {{\ncursor: {},\nnext: {},\n}}",
                quoted(cursor_param),
                quoted(next_path)
            ),
        };
        let (setup, parts) = if parts.contains('{') {
            (format!("let parts = {parts};\n"), "parts".to_string())
        } else {
            (String::new(), parts)
        };
        let call = format!(
            "request.rows(app, {}, {parts}).await",
            quoted(&operation.rows_path)
        );
        format!(
            "\nasync fn list(app: App) -> Result<Vec<Value>> {{\n{before}{request}{setup}{call}\n}}\n"
        )
    }

    fn operation(&self, rest: &RestSource, operation: &Operation) -> String {
        let name = &self.source.operations[&operation.name];
        let env = Env {
            input: Some(Code::place("input", Ty::Rec)),
            ..Env::new(self.plan)
        };
        let (before, request) = self.request(&env, rest, operation);
        let body = format!("{before}{request}");
        let creates = operation.purpose == Purpose::Create;
        // The sign-in reads its own places in the answer.
        let at = if self.is_sign_in(operation) {
            ""
        } else {
            operation.rows_path.trim()
        };
        let end = match (at.is_empty(), creates) {
            (true, false) => "request.send(app).await".to_string(),
            (false, false) => format!(
                "let answer = request.send(app).await?;\n\
                 Ok(answer.at_path({}).cloned().unwrap_or_default())",
                quoted(at)
            ),
            (empty, true) => {
                let found = if empty {
                    String::new()
                } else {
                    format!(
                        "let answer = answer.at_path({}).cloned().unwrap_or_default();\n",
                        quoted(at)
                    )
                };
                format!(
                    "let answer = request.send(app).await?;\n{found}\
                     // Without an answer the record is what was sent.\n\
                     Ok(if answer.is_empty() {{ input }} else {{ answer }})"
                )
            }
        };
        let doc = comment(
            "///",
            &format!(
                "{}: `{} {}`",
                operation.name.replace(['\n', '\r'], " "),
                operation.method.as_str(),
                self.path_text(operation)
            ),
        );
        let input = if creates || mentions(&body, "input") {
            "input"
        } else {
            "_input"
        };
        format!(
            "\n{doc}pub async fn {name}(app: App, {input}: Value) -> Result<Value> {{\n{body}{end}\n}}\n"
        )
    }

    /// The path as it is in the project, unless it holds a secret.
    fn path_text(&self, operation: &Operation) -> String {
        let path = operation.path.replace(['\n', '\r', '`'], " ");
        if self.path_is_exposed(operation) {
            path.split('?').next().unwrap_or_default().to_string()
        } else {
            path
        }
    }

    fn path_is_exposed(&self, operation: &Operation) -> bool {
        is_exposed(RestSource {
            operations: vec![Operation::new(
                "a",
                Purpose::Other,
                Method::Get,
                operation.path.as_str(),
            )],
            ..RestSource::default()
        })
    }

    /// The statements that make the request. The last one is `let request`.
    fn request(&self, env: &Env<'a>, rest: &RestSource, operation: &Operation) -> (String, String) {
        let mut before = String::new();
        let mut taken = crate::names::Taken::with(&["app", "input", "path", "request", "parts"]);
        let mut path = operation.path.trim();
        if self.path_is_exposed(operation) {
            self.report(&format!(
                "The path of “{}” holds a secret. The export leaves it out.",
                operation.name
            ));
            path = path.split('?').next().unwrap_or_default();
        }
        let path = self.path(env, path, &operation.name);
        let path = if path.starts_with("format!") {
            before.push_str(&format!("let path = {path};\n"));
            "&path".to_string()
        } else {
            path
        };
        let mut request = format!(
            "request({}, BASE, {path})",
            quoted(operation.method.as_str())
        );
        for item in &operation.query {
            let mut probe = Operation::new("a", Purpose::Other, Method::Get, "/");
            probe.query = vec![item.clone()];
            let exposed = is_exposed(RestSource {
                operations: vec![probe],
                ..RestSource::default()
            });
            let secret = match &item.secret {
                Some(secret) if !exposed => Some(secret.as_str()),
                _ if exposed => {
                    self.report(&format!(
                        "“{}” in “{}” holds a secret. The exported application asks for it \
                         instead.",
                        item.name, operation.name
                    ));
                    Some(item.name.as_str())
                }
                _ => None,
            };
            if let Some(secret) = secret {
                let ident = taken.free(&crate::names::snake(secret, "secret"));
                before.push_str(&self.secret(&ident, secret, rest));
                request.push_str(&format!(".secret_query({}, {ident})", quoted(&item.name)));
                continue;
            }
            let value = self.lowered(env.value(&item.value, true), &operation.name);
            request.push_str(&format!(".query({}, {})", quoted(&item.name), value.arg()));
        }
        let sent = operation.sent_body();
        if sent != Value::Empty && operation.method != Method::Get {
            let probe = Operation::new("a", Purpose::Other, Method::Post, "/");
            let exposed = is_exposed(RestSource {
                operations: vec![probe.body(sent.clone())],
                ..RestSource::default()
            });
            if exposed {
                self.report(&format!(
                    "What “{}” sends holds a secret. The export leaves it out.",
                    operation.name
                ));
            } else {
                let body = self.lowered(env.value(&sent, true), &operation.name);
                let creates = operation.purpose == Purpose::Create;
                let text = match body.text.as_str() {
                    "input" if !creates => "input".to_string(),
                    _ => body.arg(),
                };
                request.push_str(&match operation.body_kind {
                    BodyKind::Json => format!(".json({text})"),
                    BodyKind::Form => format!(".form({text})"),
                    BodyKind::Multipart => {
                        let files: Vec<String> =
                            operation.files.iter().map(|name| quoted(name)).collect();
                        format!(".files({text}, &[{}])", files.join(", "))
                    }
                });
            }
        }
        let signs_in = self.is_sign_in(operation);
        if signs_in {
            request.push_str(".private()");
        }
        let headers = self.needs_headers(rest);
        let outside = self
            .plan
            .sign_in()
            .is_some_and(|sign_in| sign_in.settings.oauth.is_some());
        let token = self.takes_token(rest) && (!signs_in || outside);
        let asks = self.asks_for_secret(rest);
        let wait = if asks {
            ".await?"
        } else if self.can_fail(rest) {
            "?"
        } else {
            ""
        };
        let request = if headers {
            format!("let request = with_headers(app, {request}){wait};\n")
        } else {
            format!("let request = {request};\n")
        };
        let request = if token {
            format!("{request}let request = app.authorized(request);\n")
        } else {
            request
        };
        // One statement is enough when nothing else comes between.
        let request = if token && !headers {
            request
                .replacen("let request = ", "let request = app.authorized(", 1)
                .replacen(";\nlet request = app.authorized(request);\n", ");\n", 1)
        } else {
            request
        };
        (before, request)
    }

    fn lowered(&self, code: Result<Code, String>, operation: &str) -> Code {
        code.unwrap_or_else(|why| {
            self.report(&format!("A formula in “{operation}” does not work: {why}"));
            Code::new(
                format!("formula::problem::<Value>({})", quoted(&why)),
                Ty::Val,
            )
            .failing()
        })
    }

    /// The path with every value encoded by itself.
    fn path(&self, env: &Env<'a>, path: &str, operation: &str) -> String {
        let parts = match parse_template(path) {
            Ok(parts) => parts,
            Err(error) => {
                self.report(&format!(
                    "The path of “{operation}” does not work: {}",
                    error.message
                ));
                return quoted("/");
            }
        };
        let mut pattern = String::new();
        let mut args = String::new();
        for part in &parts {
            match part {
                TemplatePart::Text(text) => pattern.push_str(text),
                TemplatePart::Formula(expr) => {
                    let value = self.lowered(env.expr(expr), operation);
                    pattern.push('\u{0}');
                    args.push_str(&format!(", path_part({})?", value.arg()));
                }
            }
        }
        if args.is_empty() {
            return quoted(&pattern);
        }
        let pattern = pattern
            .replace('{', "{{")
            .replace('}', "}}")
            .replace('\u{0}', "{}");
        format!("format!({}{args})", quoted(&pattern))
    }

    /// Asks for a secret, which is only for this web service.
    fn secret(&self, ident: &str, secret: &str, rest: &RestSource) -> String {
        let place = origin(&self.base(rest)).unwrap_or_default();
        format!(
            "let {ident} = app.secrets.get(app.ui, {}, {}).await?;\n",
            quoted(secret),
            quoted(&place)
        )
    }

    fn asks_for_secret(&self, rest: &RestSource) -> bool {
        rest.headers.iter().any(|header| {
            matches!(header.value, HeaderValue::Secret { .. }) || is_exposed_header(header)
        })
    }

    fn can_fail(&self, rest: &RestSource) -> bool {
        rest.headers.iter().any(|header| match &header.value {
            HeaderValue::Text(text) => {
                let code = Env::new(self.plan).value(&Value::text(text.as_str()), true);
                code.map_or(true, |code| code.fails)
            }
            HeaderValue::Secret { .. } => true,
        })
    }

    /// `with_headers`: what every request of the web service carries.
    fn headers(&self, rest: &RestSource) -> String {
        if !self.needs_headers(rest) {
            return String::new();
        }
        let env = Env::new(self.plan);
        let mut secrets = String::new();
        let mut chain = String::from("request");
        for header in &rest.headers {
            let name = quoted(&header.name);
            let (secret, prefix) = match &header.value {
                HeaderValue::Text(_) if is_exposed_header(header) => {
                    self.report(&format!(
                        "The header “{}” holds a secret. The exported application asks for it \
                         instead.",
                        header.name
                    ));
                    (header.name.clone(), String::new())
                }
                HeaderValue::Text(text) => {
                    let value =
                        self.lowered(env.value(&Value::text(text.as_str()), true), "headers");
                    chain.push_str(&format!(".header({name}, {})", value.to_into()));
                    continue;
                }
                HeaderValue::Secret { .. } if is_exposed_header(header) => {
                    self.report(&format!(
                        "The header “{}” holds a secret. The exported application asks for it \
                         instead.",
                        header.name
                    ));
                    (header.name.clone(), String::new())
                }
                HeaderValue::Secret { secret, prefix, .. } => (secret.clone(), prefix.clone()),
            };
            let mut taken = crate::names::Taken::with(&["app", "request"]);
            secrets.match_indices("let ").for_each(|(at, _)| {
                let name = secrets[at + 4..].split(' ').next().unwrap_or_default();
                taken.free(name);
            });
            let ident = taken.free(&crate::names::snake(&secret, "secret"));
            secrets.push_str(&self.secret(&ident, &secret, rest));
            let value = if prefix.is_empty() {
                ident
            } else {
                let prefix = quoted(&prefix.replace('{', "{{").replace('}', "}}"));
                format!("format!(\"{}{{{ident}}}\")", &prefix[1..prefix.len() - 1])
            };
            chain.push_str(&format!(".secret_header({name}, {value})"));
        }
        let asks = self.asks_for_secret(rest);
        let fails = asks || self.can_fail(rest);
        let (start, result, end) = match fails {
            true => (
                if asks { "async fn" } else { "fn" },
                "Result<Request>",
                format!("Ok({chain})"),
            ),
            false => ("fn", "Request", chain),
        };
        let app = if mentions(&secrets, "app") || mentions(&end, "app") {
            "app"
        } else {
            "_app"
        };
        format!(
            "\n/// Adds what every request to this web service carries.\n\
             {start} with_headers({app}: App, request: Request) -> {result} {{\n{secrets}{end}\n}}\n"
        )
    }
}

/// What a request reads of the application, as values: when one of them changes,
/// the rows have to be loaded again. `code` is a whole module.
fn used(plan: &Plan<'_>, code: &str, list: &str) -> Vec<String> {
    let start = list.find("\nasync fn list(").unwrap_or(list.len());
    let end = list[start..]
        .find("\n}\n")
        .map_or(list.len(), |at| start + at);
    let mut texts = vec![&list[start..end]];
    if texts[0].contains("with_headers(") {
        let at = code.find("fn with_headers(").unwrap_or(code.len());
        texts.push(&code[at..]);
    }
    let mut found = std::collections::BTreeSet::new();
    for text in texts {
        for start in ["app.vars.", "app.session.", "app.data."] {
            for (at, _) in text.match_indices(start) {
                let call = &text[at..];
                let Some(end) = end_of_call(call) else {
                    continue;
                };
                let call = &call[..end];
                let record = |variable: &crate::plan::VariablePlan| {
                    matches!(variable.kind, VariableKind::List | VariableKind::Record)
                        && call == format!("app.vars.{}.get()", variable.ident)
                };
                let is_value = call.starts_with("app.session.user(")
                    || call == "app.session.person()"
                    || call.ends_with(".selected_value()")
                    || plan.variables.iter().any(record);
                found.insert(if let Some(source) = call.strip_suffix(".rows()") {
                    format!("as_list(&{source}.rows())")
                } else if let Some(source) = call.strip_suffix(".selected()") {
                    format!("{source}.selected_value()")
                } else if is_value {
                    call.to_string()
                } else {
                    format!("{call}.into()")
                });
            }
        }
    }
    found.into_iter().collect()
}

/// Where a call such as `app.session.user("a)")` ends.
fn end_of_call(text: &str) -> Option<usize> {
    let open = text.find('(')?;
    let (mut quoted, mut escaped) = (false, false);
    for (at, c) in text[open..].char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '"' => quoted = !quoted,
            ')' if !quoted => return Some(open + at + 1),
            _ => {}
        }
    }
    None
}

/// Whether the application asks for the value of this part of an address.
pub fn is_secret_item(item: &QueryItem) -> bool {
    let mut probe = Operation::new("a", Purpose::Other, Method::Get, "/");
    probe.query = vec![item.clone()];
    item.secret.is_some()
        || is_exposed(RestSource {
            operations: vec![probe],
            ..RestSource::default()
        })
}

/// Whether a web service with only this part has a secret written out.
pub fn is_exposed(rest: RestSource) -> bool {
    !exposed_secrets(&DataSource::new("a", SourceKind::Rest(rest))).is_empty()
}

pub fn is_exposed_header(header: &Header) -> bool {
    is_exposed(RestSource {
        headers: vec![header.clone()],
        ..RestSource::default()
    })
}
