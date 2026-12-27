# Architecture

## The idea

A project is data. The Studio edits that data, the canvas draws it with real
silka widgets, and the finished application is a ready-made program (the
**player**) shipped together with the data. Building an application therefore
compiles nothing: a Mac can build for Windows and Linux, and the user needs no
developer tools.

| Crate | Job | May depend on silka |
|---|---|---|
| `studio-model` | the document, component catalog, formulas, edits with undo, checking, loading and saving | no |
| `studio-runtime` | document → silka views; state, data sources, actions; the `silka-player` binary | yes |
| `studio-package` | player + project → `.app`, `.dmg`, `.exe`, `.zip`, `.deb`, `.tar.gz` | no |
| `studio-export` | document → a readable Rust project, for developers | no |
| `studio-assistant` | a request in plain words → checked edits, through an AI service the user chose | no |
| `silka-studio` | the application the user works in | yes |

## Project on disk

A folder that works well with Git:

```text
my-app/
  project.json        everything except pages; `"format": 1`
  pages/<page id>.json
  languages/<code>.json  the translations of one more language
  assets/             pictures and icon.png
  .saving.json        only while saving, or after a save that was cut off
```

JSON is pretty-printed with a stable key order, so a small edit is a small diff.
Saving removes the files of deleted pages and never leaves a mix of two
versions: when several files change, the changes are first written into
`.saving.json`; if the computer stops in between, `load` reads through that file
and the next save cleans up. So the Studio saves once right after it opened a
folder with this file in it. A newer `format` is refused with a clear message; an
older one is migrated. Unknown fields and unknown kinds of component are kept, not
dropped; an unknown kind of action or setting needs a new `format`. Asset paths are
relative and may not leave the project folder.

A project can come from somebody else, so nothing in the folder is followed out of
it: `project.json`, `pages`, `languages`, `assets` and the files in them may not be
links, and only plain files are read. One document file has at most 64 MB, all of
them together 256 MB.

## `studio-model`

Modules: `document`, `catalog`, `action`, `source`, `formula`, `names`, `editor`,
`check`, `store`, `pack`, `templates`, `style`, `paths`, `database`, `sql`,
`import`, `pages`, `language`. The common types are
re-exported at the root of the crate.

### Document

```rust
pub struct Project {
    pub format: u32, pub id: String /* com.example.app */, pub name: String, pub version: String,
    pub icon: Option<String>, pub theme: ThemeSettings, pub window: WindowSettings,
    pub start_page: PageId, pub navigation: Navigation /* Sidebar | Tabs | None */,
    pub currency: String /* the sign for FORMAT(x, "currency") */,
    pub variables: Vec<Variable>, pub sources: Vec<DataSource>, pub sign_in: Option<SignIn>,
    pub pages: Vec<Page>, pub languages: Languages, pub extra: Extra,
}
pub struct ThemeSettings { preset: Preset /* Cupertino | Tailwind */,
    appearance: Appearance /* System | Light | Dark */, accent: Option<String /* #RRGGBB */>, extra }
pub struct WindowSettings { title: Option<String>, width, height, min_width, min_height: f64, resizable: bool, extra }
pub struct Page { pub id: PageId, pub name: String, pub icon: Option<String>, pub in_menu: bool,
    pub needs_sign_in: bool, pub roles: Vec<String>, pub on_open: Vec<Action>, pub root: Node, pub extra: Extra }
pub struct Node { pub id: NodeId, pub kind: String /* key in the catalog */, pub name: String,
    pub props: BTreeMap<String, Value>, pub layout: Layout, pub events: BTreeMap<String, Vec<Action>>,
    pub visible_when: Option<Formula>, pub enabled_when: Option<Formula>, pub children: Vec<Node>, pub extra: Extra }
pub enum Value { Text(String), Number(f64), Bool(bool), List(Vec<Value>), Record(BTreeMap<String, Value>),
    Formula(Formula), Empty }
pub struct Layout { width: Size, height: Size /* Hug | Fill | Fixed(points) */, max_width: Option<f64>,
    padding: Edges, gap: f64 /* theme steps of 4 points */, align: Align, justify: Justify,
    background: Option<String /* theme colour or #RRGGBB */>, radius: Option<String>, extra }
pub struct Variable { name, kind: VariableKind /* Text|Number|YesNo|Date|List|Record */, initial: Value,
    remember: bool, extra }
```

- `extra` holds the fields a later version wrote. Every struct has it, so make
  values with the constructors: `Project::new(name)`, `Page::new(id, name)`,
  `Node::new(kind)`, `Variable::new(name, kind)`, `DataSource::new(name, kind)`,
  `Field::new`, `Operation::new`, `Header::new`, `HeaderValue::text` / `secret`,
  `QueryItem::new`, `Pagination::page` / `offset` / `cursor`,
  `SignIn::new(source, operation, page)`.
- `PageId` and `NodeId` are strings, short and unique within the project. A page
  id is also a file name (`paths::is_page_id`).
- `Node::props` has only what differs from the catalog. Always read with
  `Node::prop(key)`, which falls back to the default.
- `Size::Fill` along the main axis is grow 1 with basis 0; across it, stretch.
- A formula in JSON is `{"$formula": "a + 1"}`, without the leading `=`.
  `Value::from_typed` and `to_typed` convert the text of a field.
- Data from outside becomes a value only through `Value::from_json`. It never
  makes a formula, and whole numbers too long to be exact become texts.
- Nesting is limited: 24 levels of components (`MAX_NODE_DEPTH`), 8 of actions
  (`MAX_ACTION_DEPTH`), 12 of values and 64 in a formula (`formula::MAX_DEPTH`).
- `document::validate` checks the structure. Loading and every edit go through
  it, so the other crates can rely on it (see its documentation).

### Catalog

`catalog() -> &'static [ComponentSpec]` is the only list of components, and
`component(kind) -> Option<&'static ComponentSpec>` finds one. The palette, the
inspector, the checker, the runtime and the export all read it. A spec has:
`kind`, `title`, `group` (Layout, Text, Input, Data, Feedback, Navigation,
Media), `icon`, `summary`, `accepts` (None | Any | Only(kinds)), `parents` (the
only kinds it can be directly in), `max_children`, `repeats` (its children are
drawn once per row), `props: &[PropSpec { key, title, help, editor, default,
group, per_row }]`, `events: &[EventSpec { key, title, gives_item }]`,
`value_prop` (which prop the user edits at run time, for example `value` of a
text field), `exposes` (what else formulas can read), `hidden` (not in the
palette) and `sample()` (the node dropped from the palette, with useful example
content). `catalog::fits(parent, child)` says whether a component may go
somewhere, or why not. `ComponentSpec` also has `prop(key)`, `event(key)`,
`exposed()` (every field formulas can read), `is_input()` and `is_container()`.

`editor` is one of: Text, LongText, Number{min,max,step}, Switch,
Choice(options), Color, Icon, Image, Options (a list of texts), Columns, Series,
Source, Field (a field of the rows in `source`), Variable, Formula. Whatever the
editor, a prop can also be a formula. `Column::list_from` / `list_to` and
`Series::list_from` / `list_to` convert the values of Columns and Series.

Version 1 has: page, row, column, grid, card, split, tabs, tab, scroll, divider,
spacer; heading, text, badge, link; button, icon_button, text_field, text_area,
number_field, checkbox, switch, radio, select, combo_box, slider, date_picker,
file_picker; table, list, line_chart, bar_chart, pie_chart, gauge, stat;
progress, spinner, alert, dialog; menu_button, breadcrumb, pagination; image,
icon. `tabs` has only `tab` children, and a `dialog` is directly in a page.

How it behaves at run time:

- An input shows its `value_prop` (and follows it when it is a formula) until
  the person edits it. It is read as `<name>.<value_prop>`; `ClearForm` returns
  to the prop. With `save_to` every change is also written to a variable.
- `source` holds the name of a data source, a formula that gives a list, or
  literal rows. Clicking a row sets `<name>.selected` and, with a data source,
  `<source>.selected`.
- `item` is the row in the children of a component that repeats, in props with
  `per_row`, in the formulas inside Columns, and in events with `gives_item`.
  Columns are therefore read with `Column::list_from` and not resolved as a
  whole.
- `search`, `filter`, `sort_by` and `descending` mean what
  `formula::pick_rows` does.
- `add_up` on a chart makes one of all rows with the same name
  (`catalog::add_up`). The export does not have it and says so.

### Formulas

One small language, like a spreadsheet: `=customers.selected.name`,
`=IF(total > 100, "High", "Low")`, `=FORMAT(total, "currency")`. Texts can embed
them: `Hello {user.name}`. Names that can be used: variables, data sources
(`source.rows`, `.selected`, `.loading`, `.error`, `.count`), inputs by component
name (`email.value`), `user` (always with `signed_in` and `roles`), `item` (inside
a list row), `result` (the answer of the action before; in `on_error` the message
of the failure), `input` (only in the requests of a web service). Names are small
letters; formulas may write them in any case.

Functions: IF, AND, OR, NOT, COUNT, SUM, AVERAGE, MIN, MAX, ROUND, ABS, CONCAT,
UPPER, LOWER, TRIM, LEN, CONTAINS, TODAY, NOW, DATE_ADD, FORMAT, FILTER_COUNT,
FIRST, LAST, EMPTY, DEFAULT. `TODAY() + 7` is a date, and a date minus a date is
a number of days. Fractions are compared to 14 digits, so `0.1 + 0.2 = 0.3` is
yes. Evaluation never panics, has a depth and step limit, and returns an error a
non-programmer can act on, with the position in the text.

```rust
pub fn parse(source: &str) -> Result<Expr, FormulaError>;       // { message, start, end } in bytes
pub trait Scope {
    fn get(&self, name: &str) -> Option<Value>;
    // With defaults. Answer `field` directly, or `customers.count` copies every row.
    fn field(&self, name: &str, field: &str) -> Option<Value>;
    fn names(&self) -> Vec<String>;
    fn now(&self) -> Moment;
    fn utc_offset_minutes(&self) -> i32;
    fn currency(&self) -> String;
}
pub fn eval(expr: &Expr, scope: &dyn Scope) -> Result<Value, FormulaError>;
pub fn eval_with_item(expr: &Expr, item: &Value, scope: &dyn Scope) -> Result<Value, FormulaError>;
pub fn eval_text(template: &str, scope: &dyn Scope) -> Result<String, FormulaError>;
pub fn parse_template(template: &str) -> Result<Vec<TemplatePart>, FormulaError>;
pub fn eval_parts(parts: &[TemplatePart], scope: &dyn Scope) -> Result<String, FormulaError>;
pub fn resolve(value: &Value, scope: &dyn Scope) -> Result<Value, FormulaError>;
pub fn resolve_template(value: &Value, scope: &dyn Scope) -> Result<Value, FormulaError>;
pub fn truthy(value: &Value) -> bool;
pub fn sort_order(a: &Value, b: &Value) -> Ordering;
pub fn pick_rows(rows: &[Value], pick: &RowPick, scope: &dyn Scope) -> Result<Vec<usize>, FormulaError>;
```

Props whose `PropSpec::is_template()` is true, and all values of actions, are
read with `resolve_template`; other props with `resolve`. `suggest` and
`suggest_in_text` complete what is typed, from the names of
`names::names_at(project, NamePlace { page, node, per_row, in_action, in_request })`.

### Actions

An `Action` is a `Step` with what to do when it fails:
`Action { step: Step, on_error: Vec<Action>, extra }`, written as
`Step::GoBack.into()` or `Action::new(step).or_else(vec![…])`. In JSON it is one
object: `{"do": "go_to_page", "page": "home", "on_error": […]}`. They run in
order; the first failure stops the list and runs `on_error` when there is one,
else shows the message. The steps: `GoToPage{page}`, `GoBack`,
`SetVariable{variable,value}`, `ShowMessage{text,tone}`,
`Confirm{title,text,confirm_label,cancel_label,danger,then,otherwise}`,
`If{when,then,otherwise}`, `Refresh{source}`, `CallSource{source,operation,input}`,
`CreateRecord{source,values}`, `UpdateRecord{source,key,values}`,
`DeleteRecord{source,key}`, `SelectRecord{source,record}`, `ClearForm{form}`,
`ValidateForm{form}`, `OpenDialog{dialog}`, `CloseDialog{dialog}`, `OpenLink{url}`,
`SaveFile{name,content,format}`, `SetLanguage{language}`, `SignIn{input,stay}`,
`SignOut`. `Step::choices()`
is the menu of actions; `describe` and `describe_event` make sentences.

### Data sources

`DataSource { name, kind, key_field, fields: Vec<Field>, sample_rows, extra }`, where
`kind` is `Rest(RestSource { base_url, headers, operations })`, `Table(TableSource
{ table })` (a local SQLite table with typed fields, in the user's data folder; it
fills `key_field` with 1, 2, 3 by itself) or `Sample(SampleSource { rows })` (rows
typed into the Studio). An `Operation` has `name`, `purpose` (List, Create, Update,
Delete, Other: how loading and the record actions find it), `method`, `path`,
`query`, `body`, `body_kind` (Json, Form, Multipart), `files` (the fields of a
multipart body that are files a person chose), `rows_path` and `pagination`. An
operation that creates or updates and has no body sends the record it is given
(`Operation::sent_body`). A `Field` also says whether it is `required`,
`automatic` (the server fills it in, so no form asks for it) and `with_time`.
Any source can have `sample_rows`,
which the canvas shows instead of calling out (`DataSource::design_rows`). Rows are
plain values, never formulas. They can be real records somebody tried a service with,
so a finished application is built without them (`Pack::without_examples`). Names of tables and their fields must pass
`source::is_table_name`; SQL uses no other text as a name.

**Databases.** `Database(DatabaseSource)` talks to a database server directly:

```rust
pub struct DatabaseSource { pub engine: DatabaseEngine /* Postgres | MySql (also MariaDB) | SqlServer */,
    pub host: String, pub port: Option<u16> /* None: the engine's own */, pub database: String,
    pub user: DatabaseUser /* Fixed(String) | AskEachPerson */, pub password: String /* NAME of the secret */,
    pub encryption: Encryption /* Verified (default) | ServerCertificate(asset path) | Off, only for this computer or a private address */,
    pub schema: String, pub table: String /* rows are listed, added, changed and deleted here */,
    pub read_only: bool, pub queries: Vec<DatabaseQuery>, pub extra: Extra }
pub struct DatabaseQuery { pub name: String, pub sql: String /* with :name parameters */,
    pub parameters: Vec<QueryParameter { name, value: formula or text }>, pub changes_data: bool, pub extra: Extra }
```

The password is never in the project; it is asked for and kept in the keychain,
like the secret of a header. Values always travel as bound parameters. Names of
tables and columns come from the project, are checked and quoted for the engine.
Lists are read page by page with search, filter and sort done by the server when
they can be translated, otherwise in memory with a stated limit. A query that is
not marked `changes_data` runs in a read-only transaction where the engine has
one. The Studio warns that everyone who has the application can use the database
with this user's rights, and suggests a user with few rights or a web service.

A header is a text or a **secret** (`{"secret": "api key", "prefix": "Bearer "}`);
the project holds only the name of the secret. The value is asked from the person
who uses the application and kept in the system's keychain. A service that wants
its key in the address gets it from `QueryItem::secret(name, secret)`; it is added
when the request is sent and is in no error text and no log. `source::exposed_secrets` recognises passwords, tokens and
keys that are written out. `SetSources` refuses new ones, and `SetVariables`
refuses them as start values. The checker reports these, and a password typed as
the value of a password field, as errors.

`SignIn { source, operation, oauth, token_path, user_path, roles_path, page, header, prefix }`:
the token is kept in memory, or in the keychain when the user asks to stay signed
in, and is sent only to that source's own origin (`source::origin`), over HTTPS or
to localhost (`source::is_private_address`). `page` is shown to people who are not
signed in. With `oauth: Some(OAuth { authorize_url, token_url, client_id, scopes,
port })` people sign in on a page of the service in their browser, with PKCE and
an answer to `http://127.0.0.1:port/`; `operation` then only tells who signed in.

`import::import(text)` reads an OpenAPI or Swagger description, a Postman
collection, a `curl` command or a JSON answer and gives `Imported`: sources, a way
to sign in, and notes for the user. Keys and passwords in the text are replaced by
names. `import::from_table` makes a source from the columns of a database table;
its example rows are invented, so real records never get into a project.
`pages::page_for(project, source)` makes the page to work with the records of a
source (list, search, dialogs to add and edit, delete), and
`pages::page_for_sign_in(project, inputs)` the page for signing in, a page for the
account, and `needs_sign_in` on all others. Both only return `Edit`s.

### Languages

`Languages { main, others: Vec<Language { code, texts }> }`. A translation
belongs to the text itself, not to its place: the same text has one translation
everywhere, and a changed text needs a new one. `language::texts` lists what can
be translated, `untranslated` what is missing, `translation_defect` whether a
translation still has the same `{formulas}`, and `Project::in_language(code)` gives
the project with the texts exchanged. An application starts in the language of the
computer when it has it; `SetLanguage` changes that and is remembered.

### Edits

All changes go through `Editor`, never directly:

```rust
pub enum Edit { InsertNode{page,parent,index,node}, RemoveNode{page,node}, MoveNode{page,node,parent,index},
    DuplicateNode{page,node}, SetProp{page,node,key,value}, ClearProp{page,node,key}, SetLayout{page,node,layout},
    SetEvent{page,node,event,actions}, SetVisibleWhen{page,node,when}, SetEnabledWhen{page,node,when},
    RenameNode{page,node,name}, WrapNode{page,node,kind}, UnwrapNode{page,node},
    AddPage{page,index}, RemovePage{page}, MovePage{page,index}, DuplicatePage{page}, UpdatePage{page,settings},
    UpdateProject{settings}, SetVariables{variables}, SetSources{sources}, SetLanguages{languages},
    RenameVariable{from,to}, RenameSource{from,to} }
pub struct EditOutcome { changed: bool, node: Option<NodeId>, page: Option<PageId> }   // what to select and show
impl Editor { fn new(Project) -> Self; fn with_seed(Project, u64) -> Self /* the same ids in every run */; fn project(&self) -> &Project;
    fn apply(&mut self, Edit) -> Result<EditOutcome, EditError>;
    fn apply_all(&mut self, label, edits) -> Result<EditOutcome, EditError>;   // one step, or nothing
    fn can_apply(&self, Edit) -> Result<(), EditError>;                        // for example while dragging
    fn undo(&mut self) -> bool; fn redo(&mut self) -> bool; fn can_undo(&self) -> bool; fn can_redo(&self) -> bool;
    fn undo_label(&self) -> Option<&str>; fn redo_label(&self) -> Option<&str>;
    fn finish_typing(&mut self);
    fn is_dirty(&self) -> bool; fn mark_saved(&mut self); fn mark_unsaved(&mut self) /* after a recovery */;
    fn revision(&self) -> u64; }
```

- `EditError` is NoPage, NoNode, NotAllowed, LastPage, NameTaken, BadName, BadValue
  or NotFound; its text is a sentence for the user. `editor::MAX_HISTORY` (200)
  steps can be undone.
- `index` counts the children as they are before the change.
- `InsertNode` is also how to paste: ids and names that are taken get new ones,
  and the formulas and actions inside follow. Moving to another page is
  `apply_all` with `RemoveNode` and `InsertNode`; the ids then stay.
- The `Rename…` edits change every formula and action that uses the name.
  `SetVariables` and `SetSources` do not.
- `PageSettings::of(page)` and `ProjectSettings::of(project)` give the settings to
  change for `UpdatePage` and `UpdateProject`.
- Typing in one field is one undo step, and so is dragging a corner. Call
  `finish_typing` when a field loses the focus or a drag ends.
- An edit that would break the document (a child where it is not accepted, a node
  into itself, the last page removed) is refused and changes nothing. Removing
  something that is still used is allowed; the checker reports what is left.

### Checking, files and templates

`check(&Project) -> Vec<Problem { severity, place: Place { page, node, spot }, message, fix }>`:
unknown names in formulas, missing pages, an input without a label, unreachable
pages, plain-HTTP addresses, duplicate names, bad colour contrast, secrets that
are written out. `check_folder(&Project, &Path)` also looks whether the pictures
exist. A build with errors is stopped; warnings are shown. `check::example_id` says
that the project still has the id it began with; only a build asks for it.

`store`: `load(folder)`, `save(&project, folder)`, `to_files`, `from_files`,
`asset_path`, `asset_defect`, `read_asset`, `import_asset`, `list_assets`, `write_atomic`,
`document_files`, `read_documents` (their content, within the limits), `no_link` (a path
inside a folder that is not reached through a link) and `private_folder` (a folder
only this user can open; everything the Studio and the applications keep is in one).
`pack`: `Pack::from_folder`, `to_bytes`, `from_bytes`, `open(path)`, `project`,
`file`, `files`, `unpack`, `without_examples`, and `appendix(&bytes)`, which is what goes after the bytes of
an executable. `templates::TEMPLATES` has blank, form, dashboard and admin;
`template(key)` finds one and `.project(name)` makes the project.

`style::COLORS`, `ICONS`, `RADII` and `SPACE_STEPS` are a copy of the tokens of
silka, because this crate does not depend on it. `studio-runtime` needs a test
that they still match.

## `studio-runtime`

```rust
pub struct LoadedProject { pub project: Project, pub folder: PathBuf }
#[derive(Clone)] pub struct Session;         // live state: variables, inputs, sources, user, current page
impl Session { pub fn new(rt: &silka::core::signals::Runtime, project: LoadedProject, mode: Mode) -> Self;
    pub fn with_services(..) -> Self;
    pub fn set_project(&self, LoadedProject);           // also while it runs: what was typed stays where it still fits
    pub fn speak(&self, code: &str) -> Result<(), String>; pub fn language(&self) -> String; }
pub enum Mode { Design, Run }
pub fn page_view(cx: &BuildCtx, session: &Session, page: &Page) -> View;   // what the canvas embeds
pub fn app_view(cx: &BuildCtx, session: &Session) -> View;                 // the whole application
pub fn player(project: LoadedProject) -> silka::App;                       // player_with: other services; player_on: another first page
pub struct Services { secrets, data, open_link, files, limits, language, watch }  // everything outside the application
```

`Services::system` is the real computer, `Services::in_memory` keeps nothing (the
canvas and tests), and `Services::preview` is for trying a project out: tables and
remembered values are kept under `<project id>.preview`, so that a preview never
changes the data of the finished application, and passwords that were entered in
the Studio are used without asking again.

In `Mode::Design` nothing is executed: no request, no database, no action, and
sample rows are shown. Every node's view is wrapped so the canvas can find it by
`NodeId` (`design_node` in silka). A component that cannot be drawn shows a
labelled box instead of failing the page. Network and database work runs off the
UI thread through `silka` tasks. REST answers are limited to 20 MB, 30 seconds a
request, 120 seconds and 50,000 rows a list. The runtime follows redirects itself:
at most 5, and secrets, tokens and the body go only to the origin they belong to.
All files of one request together may have 100 MB.
SQL is always parameterised; identifiers come only from the checked schema.

`database::{Database, Access, Table, Ask}` is the same for PostgreSQL, MySQL,
MariaDB and SQL Server, and is also what the dialogs of the Studio use to look at
a server. It keeps at most 3 connections. An answer has at most 50,000 rows and
64 MB. Conditions, order and page of a list go to the server when they mean the
same there; the rest is done in memory.

`silka-player` finds its project in this order: a path argument, a pack appended
to the executable, and `project.pack` in the bundle's Resources or next to the
executable. The appended one comes first because it is a part of what was signed; a
file next to a program in a folder for downloads can be from anybody. It never opens a console window on Windows.

`silka-player --self-test` is handled before anything else: it opens no window,
checks SQLite, a TLS client and one headless frame, and answers through the
exit code. The release workflow runs it on every system.

**Working with the player from outside** (`remote`, `watch`). With
`SILKA_PLAYER_LOG=1` the player writes a line `silka-run {"event": ...}` for every
page, action, request, message and error. What a person entered, keys and answers
are never in it. Started by the Studio it listens for `{"do": "reload"}`, and it
ends when the Studio does. `silka-player <project> --headless [--page=<id>]` opens
no window and does what each line of its input says:

| Command | Does |
|---|---|
| `{"do": "click", "label": "Save"}` | clicks the control with this label, the front one of several |
| `{"do": "fill", "label": "Name", "text": "Ann"}` | replaces the text of an input |
| `{"do": "key", "key": "enter"}` | presses enter, escape, tab, space, up or down |
| `{"do": "wait", "text": "Saved", "seconds": 5}` | waits until this is on the screen |
| `{"do": "look"}` | tells what a screen reader could say |
| `{"do": "picture", "file": "page.png"}` | writes a picture |
| `{"do": "scroll", "by": 200}` | turns the wheel |
| `{"do": "reload"}` | reads the project folder again |

Without a window nothing is kept: keys and tables are gone when it ends. Other
data that a person would see is in the answers, so use invented data.

Tables, lists, scroll areas and split views need a height. When the layout says
"hug" inside a page of open height, the runtime gives them a sensible default
height, so that no document can crash the canvas or the application.

HTTP goes through `ureq` 3 with rustls (aws-lc-rs), SQLite through `rusqlite`
with `bundled`; both build for all six targets from one Mac.

## `studio-package`

A **pack** is one file: the magic `SILKAPK1`, a manifest with the SHA-256 of
every file, and the files compressed. Reading checks sizes, hashes and paths.
Appended to an executable, it ends with its length and the magic again.
Pack reading and writing live in `studio-model` (`pack` module), because the
runtime needs them too.

```rust
pub enum Target { MacArm64, MacX64, WindowsX64, WindowsArm64, LinuxX64, LinuxArm64 }
pub enum Output { MacApp, MacDmg, WindowsExe, WindowsZip, LinuxDeb, LinuxTarGz }
pub struct Options { publisher: Option<String>, mac_signing: Option<MacSigning>,
    windows_signing: Option<WindowsSigning>, cancel: Cancel }
pub struct Built { files: Vec<PathBuf>, notes: Vec<String> /* for the user, such as "not signed" */ }
pub fn build_with(folder: &Path, target: Target, outputs: &[Output], runtimes: &Runtimes, out: &Path,
    options: &Options, progress: &dyn Fn(Progress)) -> Result<Built, BuildError>;   // `build` has no options
```

`Runtimes` looks for `<target>/silka-player[.exe]` in `SILKA_STUDIO_RUNTIMES`,
next to the Studio, and in the user's cache; what is missing is downloaded from
this repository's release of the same version and checked against the published
SHA-256. Locally a runtime is `runtimes/<target>/silka-player[.exe]` with
`runtimes/SHA256SUMS`; in a release the files are flat, `silka-player-<target>[.exe]`,
and lose the executable bit, which has to be set again. The icon goes into the `.icns`, into the resources of the copied `.exe`
(rewritten in pure Rust, on any system), and into the Linux icon folders. On a
Mac the `.app` gets an ad-hoc signature, or the user's Developer ID when one is
chosen. Everything except `.dmg` and signing works on every system.

`scripts/build-runtimes.sh` builds the players on a developer's Mac (cargo,
cargo-xwin, Docker); `.github/workflows/runtimes.yml` builds all six on native
runners and publishes them with checksums.

## `studio-assistant`

The user describes an application or a change ("add a page with our suppliers and
a form to add one"); the assistant proposes changes, the Studio shows them on the
canvas, and nothing is kept until the user accepts. Accepting is one undo step.

- **Service.** The user chooses it: any service that speaks the widely used
  chat-completions protocol (`POST {address}/chat/completions`, with tools, and
  `GET {address}/models`), including one that runs on the same computer, for
  example Ollama. The address, the model and the key are the user's own. The key
  is kept in the keychain, never in a project, a log or an error text, and goes
  only to that address, over HTTPS or to this computer.
- **What is sent** is shown before the first request and on demand: the request,
  the structure of the project and the names of fields. Never: secrets, rows
  of real data, sample rows (unless allowed), pictures or paths on this computer.
- **How.** The model works with a few tools: look at a page, look up a component
  in the catalog, propose edits, ask the user a question. Proposed edits are
  parsed strictly, applied to a copy with `Editor`, and checked with `check()`;
  errors go back to the model a limited number of times. The answer can only
  become `Edit`s: no code runs, nothing is fetched, no file is written. Text
  inside the project or from a service is data, never an instruction.
- A busy service is asked again after a moment (`Step::Waiting`).
- Requests stream, can be stopped, and have limits on size, time and rounds.

```rust
pub trait Service { fn chat(&self, request: &ChatRequest, on: &mut dyn FnMut(ChatEvent)) -> Result<ChatAnswer, ServiceError>; }
pub fn propose(service: &dyn Service, project: &Project, ask: &Ask, stop: &Cancel,
    on: &mut dyn FnMut(Step)) -> Result<Proposal, AssistError>;
pub struct Proposal { edits: Vec<Edit>, summary: String, changes: Vec<String>, outside: Vec<String> /* new addresses */,
    problems: Vec<Problem>, question: Option<String>, choices: Vec<String>, touched: Vec<(PageId, NodeId)>,
    project: Project /* with the edits in it */, rounds: usize, usage: Usage }
impl Proposal { fn on(&self, &Project) -> Option<Self>; }           // the same on a project that changed meanwhile
pub fn preview(project: &Project, ask: &Ask) -> ChatRequest;        // word for word what would be sent
pub fn try_out(service: &dyn Service, stop: &Cancel) -> Result<bool, ServiceError>;   // does the model use tools?
pub fn write_formula(..) -> Result<WrittenFormula, AssistError>;    // one formula, checked before it is shown
```

## `silka-studio`

One window: a toolbar (undo, redo, save, page, size, zoom, Preview, Build); on the
left **Components** (searchable palette), **Layers** and **Pages**; in the middle
the canvas; on the right **Selection** (**Properties**, **Layout**, **Actions**)
and **Assistant**; below, on demand, **Problems**, **Preview**, **Data** and
**History**.

- Drag from the palette to the canvas or the layer tree; a line shows where it
  will land. Drag on the canvas to move, handles to resize, arrows to reorder.
  Everything the mouse can do, the keyboard can do as well.
- Copy, paste, duplicate, delete, wrap in a row or card, undo and redo.
- Actions are cards read as sentences ("When clicked: go to Customers").
- Formula fields suggest names and show the current result or the error.
- Starting screen: recent projects, templates (Blank, Admin, Form, Dashboard) and a
  field to describe the application to the assistant.
- Data and its fields can be dragged onto the page (`canvas::DataItem`): a source
  becomes a list, a field an input or a text that shows it.
- Autosave to a recovery file; after a crash the Studio offers to restore.
- Preview runs the real player in a second process.
- Build asks for systems and kinds of file, shows progress, then opens the folder.

- The assistant is a tab at the right; its proposal is drawn on the canvas.
- **History** saves versions with Git, says in words what changed, and shares the
  project. The program Git never writes the files of the project: the Studio reads
  a version, makes `Edit`s from it and saves as usual. A project that came with
  dangerous Git settings can start nothing: hooks are off, also those in the
  settings; only `Git::far` may use the network, so Git cannot fetch a missing part
  by itself; and nothing is sent or fetched while the folder has settings that start
  a program or name a second address. Hooks of a shared folder on this computer do
  not run either. Two versions are put together page by
  page, and the user decides where both changed the same thing.

State lives in one `Studio` value of signals in the environment; panels read it
and send `Edit`s. Every command is once in `commands`; the menus, the toolbar, the
shortcuts and the command search read that list.

| Module | Job |
|---|---|
| `shell`, `start`, `dialogs`, `popup`, `kit`, `area`, `icons` | the window, the start screen and the small controls |
| `studio`, `files`, `settings`, `host`, `commands` | what is open and selected, saving, what is remembered |
| `palette`, `pages`, `layers`, `rows` | the left side |
| `canvas::{look, place, point, size, write}` | drawing, dropping, the pointer, resizing, typing on the page |
| `inspector`, `actions`, `formula_field` | the right side |
| `assistant::{panel, proposal, setup, formula, keep}` | the assistant |
| `data::{editor, service, database, import, sheet, grid, sign_in, trial, secrets, ..}` | where the data comes from |
| `project`, `languages`, `problems` | settings, translations, mistakes |
| `preview::{player, log, panel}` | the player in a second process, and what it tells |
| `git::{run, repo, words, versions, restore, merge, sharing, library, panel}` | history, sharing, shared components |
| `build_dialog::{form, export}` | the finished files, and a project for developers |

The Studio keeps its own things in one data folder: `studio.json`, `recovery/`
(unsaved work), `preview/` (copies that are shown), `choices/` (what was chosen for
building), `libraries/` (copies of shared ones) and `assistant/` (conversations).
Keys are in the keychain and nowhere else.

### Trying it out

`crates/studio/tests/common` drives the whole window without a screen.
`STUDIO_PICTURES=<folder>` makes the tests write pictures, light and dark.
`tests/walk.rs` walks the way of a first user, from an empty project to the running
application; it needs Docker or a service and is left out unless asked for:

```bash
SILKA_STUDIO_RUNTIMES=$PWD/runtimes cargo test -p silka-studio --test walk -- --ignored --test-threads=1 a_shop a_guest
```
