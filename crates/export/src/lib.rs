//! Turns a project of the Studio into a Rust project that uses silka.
//!
//! The result is meant to be read and continued by a developer: a module for
//! each page and each data source, typed rows, and formulas as plain Rust. The
//! few hundred lines every application shares are in its `kit` folder.
//!
//! ```no_run
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! use std::path::Path;
//! use studio_export::{export, ExportOptions};
//!
//! let folder = Path::new("my-project");
//! let project = studio_model::load(folder)?;
//! let report = export(&project, folder, Path::new("my-app"), &ExportOptions::default())?;
//! for todo in &report.todos {
//!     println!("{}: {}", todo.place, todo.message);
//! }
//! # Ok(())
//! # }
//! ```
//!
//! | Module | Job |
//! |---|---|
//! | `clean` | no passwords, tokens or keys |
//! | `plan`, `names` | what everything is called in Rust, and its type |
//! | `code`, `lower` | formulas as expressions |
//! | `page`, `action`, `data`, `shell` | the code of the modules |
//! | `imports`, `format` | the `use` lines, and the layout of rustfmt |
//! | `write` | the folder, without losing the work of a developer |

mod action;
mod clean;
mod code;
mod data;
mod format;
mod imports;
mod kit;
mod lower;
mod names;
mod page;
mod plan;
mod shell;
mod write;

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use studio_model::language::{language_title, USUAL};
use studio_model::store::{list_assets, read_asset};
use studio_model::{Project, SourceKind, StoreError, Value};

use crate::page::PageCode;
use crate::plan::Plan;

/// Where the exported project gets silka from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SilkaSource {
    /// From crates.io, such as `0.1`.
    Version(String),
    /// A copy on this computer.
    Path(PathBuf),
    Git {
        url: String,
        rev: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportOptions {
    pub silka: SilkaSource,
    /// Replaces files that a developer changed since the last export. Never
    /// `src/custom.rs`.
    pub overwrite_changed: bool,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            silka: SilkaSource::Version("0.1".into()),
            overwrite_changed: false,
        }
    }
}

/// What the export did. Paths are inside the folder of the export.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ExportReport {
    pub written: Vec<PathBuf>,
    pub unchanged: Vec<PathBuf>,
    /// Changed by a developer since the last export, so left as they are.
    pub kept: Vec<PathBuf>,
    /// Written by an earlier export, and no longer needed.
    pub obsolete: Vec<PathBuf>,
    /// What could not be translated. The code has a `TODO` at the same place.
    pub todos: Vec<Todo>,
}

/// Something a developer has to finish.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Todo {
    /// The page and the component, or the data source.
    pub place: String,
    pub message: String,
}

#[derive(Debug)]
pub enum ExportError {
    /// The project itself is damaged.
    Invalid(String),
    /// The folder has files that do not come from an export.
    NotEmpty(PathBuf),
    /// The folder is inside the project, or the other way round.
    SameFolder(PathBuf),
    Store(StoreError),
    Io {
        path: PathBuf,
        error: std::io::Error,
    },
}

impl fmt::Display for ExportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(why) => write!(f, "This project cannot be exported: {why}"),
            Self::NotEmpty(path) => write!(
                f,
                "The folder {} has other files in it. Choose an empty folder, or the one of an \
                 earlier export.",
                path.display()
            ),
            Self::SameFolder(path) => write!(
                f,
                "{} belongs to the project. Choose a folder outside of it.",
                path.display()
            ),
            Self::Store(error) => error.fmt(f),
            Self::Io { path, error } => write!(f, "{}: {error}", path.display()),
        }
    }
}

impl std::error::Error for ExportError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Store(error) => Some(error),
            Self::Io { error, .. } => Some(error),
            _ => None,
        }
    }
}

/// Writes a project as a Rust project into the folder `out`. `folder` is where
/// the project is, for its pictures.
pub fn export(
    project: &Project,
    folder: &Path,
    out: &Path,
    options: &ExportOptions,
) -> Result<ExportReport, ExportError> {
    studio_model::document::validate(project)
        .map_err(|why| ExportError::Invalid(why.to_string()))?;
    if inside(out, folder) || inside(folder, out) {
        return Err(ExportError::SameFolder(out.to_path_buf()));
    }
    let mut report = ExportReport::default();
    let (project, secrets) = clean::without_secrets(project);
    let files = files(&project, folder, options, secrets, &mut report)?;
    write::write(
        out,
        &files,
        &["src/custom.rs"],
        options.overwrite_changed,
        &mut report,
    )?;
    Ok(report)
}

fn inside(path: &Path, folder: &Path) -> bool {
    // A folder that is not there yet is where the folder around it really is,
    // which a link in the path can hide.
    let full = |path: &Path| -> std::io::Result<PathBuf> {
        let path = std::path::absolute(path)?;
        let real = path.ancestors().find_map(|around| {
            let rest = path.strip_prefix(around).ok()?;
            Some(around.canonicalize().ok()?.join(rest))
        });
        Ok(real.unwrap_or(path))
    };
    match (full(path), full(folder)) {
        (Ok(path), Ok(folder)) => path.starts_with(folder),
        _ => false,
    }
}

const MARK: &str =
    "// Made by Silka Studio. The next export replaces this file, unless you change it.\n";

/// The code has the texts of the main language in it, and nothing else yet.
fn languages(project: &Project, plan: &Plan<'_>) {
    let languages = &project.languages;
    let titles: Vec<&str> = languages
        .others
        .iter()
        .map(|language| language_title(&language.code))
        .collect();
    if !titles.is_empty() {
        plan.todo(
            "Languages",
            format!(
                "The exported application speaks only {}. The translations into {} are not in it.",
                language_title(&languages.main),
                titles.join(", ")
            ),
        );
    }
    if languages.main != USUAL {
        plan.todo(
            "Languages",
            "Numbers and dates are written the English way, such as 1,234.50.",
        );
    }
}

fn files(
    project: &Project,
    folder: &Path,
    options: &ExportOptions,
    secrets: Vec<Todo>,
    report: &mut ExportReport,
) -> Result<BTreeMap<String, Vec<u8>>, ExportError> {
    let plan = Plan::new(project);
    plan.todos.replace(secrets);
    languages(project, &plan);
    let mut files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut guide: Vec<(String, String)> = Vec::new();
    let mut code: Vec<(String, String, String)> = Vec::new();

    // The pages come first: they decide which fields the rows need.
    let mut parts = Vec::new();
    for page in &plan.pages {
        let writer = PageCode::new(&plan, page);
        let module = writer.module();
        let what = format!("The page “{}”.", page.page.name);
        code.push((format!("src/pages/{}.rs", page.ident), what, module.clone()));
        parts.push(shell::PageParts {
            ident: page.ident.clone(),
            variant: page.variant.clone(),
            state: writer.has_state(),
            overlays: writer.has_overlays(),
            code: module,
        });
    }
    let pages = shell::pages(&plan, &parts);
    let has = |name: &str| pages.contains(&format!("fn {name}(self"));
    let state = shell::StateParts {
        has_pages_state: parts.iter().any(|part| part.state),
        opened: has("opened"),
        left: has("left"),
        load: has("load"),
    };
    let what = "Everything the application remembers while its window is open.";
    code.push((
        "src/state.rs".into(),
        what.into(),
        shell::state(&plan, &state),
    ));

    let icon = project.icon.as_deref().filter(|icon| !icon.is_empty());
    let mut assets = Assets {
        folder,
        files: Vec::new(),
    };
    let icon = icon.filter(|icon| {
        let there = assets.add(icon);
        if !there {
            plan.todo("Icon", format!("The picture “{icon}” is missing."));
        }
        there && icon.to_lowercase().ends_with(".png")
    });

    // The pictures.
    let pictures = pictures(&plan, &mut assets);
    let shows_pictures = code.iter().any(|(_, _, code)| code.contains("picture("));
    if shows_pictures {
        code.push((
            "src/assets.rs".into(),
            "The pictures of the application.".into(),
            asset_module(&pictures),
        ));
    }

    // The data last: by now every field that is used is known.
    let mut followed = Vec::new();
    if !plan.sources.is_empty() {
        for source in &plan.sources {
            let module = data::module(&plan, source);
            if module.code.contains("\nfn used(") {
                followed.push(source.ident.as_str());
            }
            for (file, what) in module.assets {
                if !assets.add(&file) {
                    let what = format!("{what} “{file}” is missing.");
                    plan.todo(source.source.name.as_str(), what);
                }
            }
            let place = match &source.source.kind {
                SourceKind::Rest(_) => "from a web service",
                SourceKind::Table(_) => "in a table on this computer",
                SourceKind::Database(_) => "in a database",
                SourceKind::Sample(_) => "that are part of the application",
            };
            let what = format!("The rows of `{}`, {place}.", source.source.name);
            code.push((format!("src/data/{}.rs", source.ident), what, module.code));
            if let Some(json) = module.json {
                files.insert(format!("src/data/{}.json", source.ident), json.into_bytes());
            }
        }
        let what = "Where the data comes from.";
        code.push((
            "src/data/mod.rs".into(),
            what.into(),
            shell::data(&plan, &followed),
        ));
    }
    let app = shell::AppParts {
        icon: icon.map(str::to_string),
        overlays: has("overlays"),
        opened: state.opened,
        follows: !followed.is_empty(),
    };
    let what = "The window: its settings, the menu, and what lies above the pages.";
    code.push(("src/app.rs".into(), what.into(), shell::app(&plan, &app)));
    code.push((
        "src/pages/mod.rs".into(),
        "The pages of the application.".into(),
        pages,
    ));

    let rows: Vec<(String, String)> = plan
        .sources
        .iter()
        .flat_map(|source| {
            let module = format!("crate::data::{}", source.ident);
            [
                (module, source.row.clone()),
                ("crate::data".into(), source.ident.clone()),
            ]
        })
        .chain([("crate".to_string(), "custom".to_string())])
        .collect();
    let mut used = Vec::new();
    for (path, what, body) in &code {
        let own = path
            .trim_start_matches("src/")
            .trim_end_matches(".rs")
            .trim_end_matches("/mod");
        let own = format!("crate::{}", own.replace('/', "::"));
        let imports = imports::imports(body, &own, &rows);
        let between = if imports.is_empty() { "" } else { "//~\n" };
        let left = left_to_do(&plan, path, body);
        let body = body.replace("\n\n", "\n//~\n");
        let body = body.strip_prefix('\n').unwrap_or(&body);
        let source = format!(
            "{MARK}{}\n{left}{imports}{between}{body}",
            shell::head(what)
        );
        let text = format::rust(&source);
        used.push(text.clone());
        files.insert(path.clone(), text.into_bytes());
    }

    // The kit: only the modules somebody uses.
    let package = package_name(&project.name);
    let krate = package.replace('-', "_");
    let kit = kit::needed(&used);
    for (name, text) in &kit {
        files.insert(
            format!("src/kit/{name}.rs"),
            format!("{MARK}{text}").into_bytes(),
        );
    }
    let mut kit_modules: Vec<&str> = kit.iter().map(|(name, _)| *name).collect();
    if kit_modules.contains(&"server") {
        kit_modules.push("database");
        kit_modules.sort_unstable();
        for (name, text) in kit::database() {
            files.insert(
                format!("src/kit/database/{name}.rs"),
                format!("{MARK}{text}").into_bytes(),
            );
        }
    }
    let list: String = kit_modules
        .iter()
        .map(|name| format!("pub mod {name};\n"))
        .collect();
    files.insert(
        "src/kit/mod.rs".into(),
        format!("{MARK}//! What every exported application shares.\n\n{list}").into_bytes(),
    );

    // The project around it.
    let mut modules = vec!["app", "custom", "kit", "pages", "state"];
    if shows_pictures {
        modules.push("assets");
    }
    if !plan.sources.is_empty() {
        modules.push("data");
    }
    modules.sort_unstable();
    let list: String = modules
        .iter()
        .map(|name| format!("pub mod {name};\n"))
        .collect();
    // Letters nobody can see are left out: TOML writes them differently.
    let title: String = project
        .name
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|c| !c.is_control() && !c.escape_debug().to_string().starts_with("\\u{"))
        .collect();
    let title = title.trim().to_string();
    files.insert(
        "src/lib.rs".into(),
        format!("{MARK}//! {title}\n\n{list}").into_bytes(),
    );
    let main = format!(
        "{MARK}#![cfg_attr(not(debug_assertions), windows_subsystem = \"windows\")]\n\n\
         use {krate}::app::{{view, window, ID}};\nuse {krate}::kit::place::Place;\n\n\
         fn main() -> silka::Result {{\n    window(Place::of_user(ID)).run(view)\n}}\n"
    );
    files.insert("src/main.rs".into(), main.into_bytes());
    let tests = shell::tests(&krate).replace("\n\n", "\n//~\n");
    let tests = tests.trim_start_matches('\n');
    files.insert(
        "tests/pages.rs".into(),
        format::rust(&format!("{MARK}//~\n{tests}")).into_bytes(),
    );
    files.insert("src/custom.rs".into(), shell::CUSTOM.as_bytes().to_vec());
    files.insert("theme.silka".into(), shell::THEME.as_bytes().to_vec());
    files.insert(".gitignore".into(), shell::GITIGNORE.as_bytes().to_vec());
    let has_kit = |name: &str| kit.iter().any(|(known, _)| *known == name);
    let cargo = shell::cargo(&shell::CargoParts {
        package: &package,
        version: &version(&project.version),
        description: &title,
        silka: &options.silka,
        rest: has_kit("rest"),
        table: has_kit("sqlite"),
        browser: has_kit("oauth"),
        database: has_kit("server"),
    });
    files.insert("Cargo.toml".into(), cargo.into_bytes());
    for (path, bytes) in assets.files {
        files.insert(path, bytes);
    }

    for (path, what) in [
        (
            "src/app.rs",
            "the window: its settings, the menu, and what lies above the pages",
        ),
        (
            "src/state.rs",
            "`App`: everything the application remembers while it is open",
        ),
    ] {
        guide.push((path.into(), what.into()));
    }
    for page in &plan.pages {
        guide.push((
            format!("src/pages/{}.rs", page.ident),
            format!("the page “{}”", page.page.name),
        ));
    }
    for source in &plan.sources {
        guide.push((
            format!("src/data/{}.rs", source.ident),
            format!(
                "the rows of `{}`: their type, and where they come from",
                source.source.name
            ),
        ));
    }
    guide.push(("src/custom.rs".into(), "your own functions".into()));
    guide.push((
        "src/kit/".into(),
        "what every exported application shares".into(),
    ));
    guide.push((
        "theme.silka".into(),
        "colours and sizes to try out while the application runs".into(),
    ));
    files.insert(
        "README.md".into(),
        shell::readme(&plan, &guide).into_bytes(),
    );
    report.todos = plan.todos.into_inner();
    Ok(files)
}

struct Assets<'a> {
    folder: &'a Path,
    files: Vec<(String, Vec<u8>)>,
}

impl Assets<'_> {
    /// Copies a file of the project. False when it is not there.
    fn add(&mut self, path: &str) -> bool {
        if self.files.iter().any(|(known, _)| known == path) {
            return true;
        }
        match read_asset(self.folder, path) {
            Ok(bytes) => {
                self.files.push((path.to_string(), bytes));
                true
            }
            Err(_) => false,
        }
    }
}

/// What is left to do in a module and is not marked in its code already.
fn left_to_do(plan: &Plan<'_>, path: &str, body: &str) -> String {
    let page = plan
        .pages
        .iter()
        .find(|page| path == format!("src/pages/{}.rs", page.ident));
    let source = plan
        .sources
        .iter()
        .find(|source| path == format!("src/data/{}.rs", source.ident));
    let is_variable = |place: &str| plan.variables.iter().any(|variable| variable.name == place);
    let mut lines = String::new();
    for todo in plan.todos.borrow().iter() {
        let here = match (page, source) {
            (Some(page), _) => {
                let rest = todo.place.strip_prefix(page.page.name.as_str());
                rest.is_some_and(|rest| rest.is_empty() || rest.starts_with(" / "))
            }
            (_, Some(source)) => todo.place == source.source.name,
            _ => path == "src/state.rs" && is_variable(&todo.place),
        };
        if here && !body.contains(&format!("// TODO: {}\n", todo.message)) {
            // The page is known here, so its component is enough.
            let place = todo.place.split_once(" / ").filter(|_| page.is_some());
            let place = place.map_or(todo.place.as_str(), |(_, component)| component);
            let line = format!("TODO: {place}: {}", todo.message).replace(['\n', '\r'], " ");
            lines.push_str(&page::comment("//", &line));
        }
    }
    if !lines.is_empty() {
        lines.push_str("//~\n");
    }
    lines
}

/// The pictures the pages can show: the ones that are named, or all of them
/// when a formula chooses.
fn pictures(plan: &Plan<'_>, assets: &mut Assets<'_>) -> Vec<String> {
    let mut paths = Vec::new();
    let mut any = false;
    for page in &plan.pages {
        for node in page.nodes.iter().filter(|node| node.node.kind == "image") {
            match node.node.prop("image") {
                Value::Text(path) if path.contains('{') => any = true,
                Value::Text(path) if !path.is_empty() => {
                    let place = format!("{} / {}", page.page.name, node.node.name);
                    if !path.to_lowercase().ends_with(".png") {
                        let what = "is not a PNG file, so it is not shown. Convert it.";
                        plan.todo(place, format!("“{path}” {what}"));
                    } else if !assets.add(&path) {
                        plan.todo(place, format!("The picture “{path}” is missing."));
                    } else if !paths.contains(&path) {
                        paths.push(path);
                    }
                }
                Value::Formula(_) => any = true,
                _ => {}
            }
        }
    }
    if any {
        for path in list_assets(assets.folder).unwrap_or_default() {
            let png = path.to_lowercase().ends_with(".png");
            if png && !paths.contains(&path) && assets.add(&path) {
                paths.push(path);
            }
        }
    }
    paths.sort();
    paths
}

fn asset_module(paths: &[String]) -> String {
    let arms: String = paths
        .iter()
        .map(|path| {
            let file = code::quoted(&format!("../{path}"));
            format!("{} => include_bytes!({file}),\n", code::quoted(path))
        })
        .collect();
    let doc = "/// The contents of a picture by its path, such as `assets/logo.png`.";
    if arms.is_empty() {
        return format!(
            "\n{doc}\npub fn find(_path: &str) -> Option<&'static [u8]> {{\nNone\n}}\n"
        );
    }
    format!(
        "\n{doc}\npub fn find(path: &str) -> Option<&'static [u8]> {{\n\
         Some(match path {{\n{arms}_ => return None,\n}})\n}}\n"
    )
}

/// A name cargo accepts.
fn package_name(name: &str) -> String {
    let name = names::snake(name, "application").replace('_', "-");
    let name = name.trim_end_matches('-');
    // These would hide a crate the project needs, or a folder of cargo.
    match name {
        "silka" | "test" | "core" | "std" | "alloc" | "chrono" | "ureq" | "rusqlite"
        | "serde-json" | "aws-lc-rs" | "build" | "deps" | "examples" | "incremental" => {
            format!("{name}-app")
        }
        _ if kit::DATABASE_CRATES.contains(&name.replace('-', "_").as_str())
            || kit::DATABASE_CRATES.contains(&name) =>
        {
            format!("{name}-app")
        }
        _ => name.to_string(),
    }
}

/// The version in the form cargo wants: three numbers.
fn version(text: &str) -> String {
    let mut numbers = text.split('.').map(|part| {
        let digits: String = part.chars().take_while(char::is_ascii_digit).collect();
        digits.parse::<u32>().unwrap_or(0)
    });
    let mut next = || numbers.next().unwrap_or(0);
    format!("{}.{}.{}", next(), next(), next())
}
