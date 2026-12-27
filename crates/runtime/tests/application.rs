//! The window around the pages: its look, its navigation, where it finds its
//! project, and what a service can never do to it.

mod common;

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use common::server::{Answer, Server};
use common::{load, template, Window};
use serde_json::json;
use silka::widgets::active_theme;
use studio_model::pack::{appendix, Pack};
use studio_model::source::{Header, HeaderValue, RestSource};
use studio_model::{
    store, Appearance, DataSource, Method, Navigation, Node, Operation, Preset, Project, Purpose,
    SourceKind, Value,
};
use studio_runtime::project::{find, LoadError};
use studio_runtime::{message_app, player_view, player_with, Limits, Services};

#[test]
fn navigation_in_a_bar_at_the_top_or_none_at_all() {
    let mut project = template("form");
    let titles: Vec<String> = project.pages.iter().map(|page| page.name.clone()).collect();
    assert!(titles.len() > 1);
    project.navigation = Navigation::Tabs;
    let mut window = Window::new(project.clone());
    window.picture("navigation-tabs");
    for title in titles.iter().rev() {
        window.click(title);
    }
    window.click(&titles[1]);
    let second = window.ui.access_dump();
    window.click(&titles[0]);
    assert_ne!(second, window.ui.access_dump());

    project.navigation = Navigation::None;
    let mut window = Window::new(project);
    window.expect_not(&titles[1]);
    window.picture("navigation-none");
}

#[test]
fn the_look_is_the_one_of_the_project() {
    let look = |preset, appearance, accent: Option<&str>| {
        let mut project = template("blank");
        project.theme.preset = preset;
        project.theme.appearance = appearance;
        project.theme.accent = accent.map(Into::into);
        let seen = Rc::new(RefCell::new(None));
        let log = seen.clone();
        let mut ui = player_with(load(project), Services::in_memory()).test(move |cx| {
            *log.borrow_mut() = Some(active_theme());
            player_view(cx)
        });
        ui.advance(3);
        let theme = seen.borrow_mut().take().unwrap();
        theme
    };
    let light = look(Preset::Cupertino, Appearance::Light, None);
    let dark = look(Preset::Cupertino, Appearance::Dark, None);
    let red = look(Preset::Cupertino, Appearance::Light, Some("#CC2200"));
    let other = look(Preset::Tailwind, Appearance::Light, None);
    assert_ne!(light.color.background, dark.color.background);
    assert_eq!(light.color.background, red.color.background);
    assert_ne!(light.color.accent, red.color.accent);
    assert_ne!(light.radius, other.radius);
}

/// A folder of its own for one test, removed at the end.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let name = format!("studio-runtime-{name}-{}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&folder).unwrap();
        Self(folder)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn the_project_is_found_where_it_can_be() {
    let folder = Folder::new("find");
    let bundle = folder.0.join("My App.app/Contents/MacOS");
    let resources = folder.0.join("My App.app/Contents/Resources");
    let source = folder.0.join("source");
    std::fs::create_dir_all(&bundle).unwrap();
    std::fs::create_dir_all(&resources).unwrap();
    std::fs::create_dir_all(&source).unwrap();
    let program = bundle.join("program");
    std::fs::write(&program, b"not really a program, but long enough to be one").unwrap();
    let named = |name: &str| {
        let mut project = template("form");
        project.name = name.into();
        project
    };
    let packed = |project: &Project, folder: &std::path::Path| {
        store::save(project, folder).unwrap();
        Pack::from_folder(folder).unwrap().to_bytes().unwrap()
    };
    let name = |argument: Option<&std::path::Path>| {
        find(argument, Some(&program)).map(|found| found.project.name)
    };

    // Nothing anywhere.
    assert_eq!(name(None), Err(LoadError::None));

    // Next to the program, and before that in the bundle.
    let pack = packed(&named("Beside"), &source);
    std::fs::write(bundle.join("project.pack"), pack).unwrap();
    assert_eq!(name(None).unwrap(), "Beside");
    let pack = packed(&named("Bundled"), &source);
    std::fs::write(resources.join("project.pack"), pack).unwrap();
    assert_eq!(name(None).unwrap(), "Bundled");

    // At the end of the program itself: a file beside it does not replace what
    // was built and signed as one.
    let plain = std::fs::read(&program).unwrap();
    let pack = packed(&named("Appended"), &source);
    let bytes = [plain.clone(), appendix(&pack)].concat();
    std::fs::write(&program, bytes).unwrap();
    assert_eq!(name(None).unwrap(), "Appended");

    // What the person asks for comes first, even when it cannot be opened.
    packed(&named("Asked"), &source);
    assert_eq!(name(Some(&source)).unwrap(), "Asked");
    let missing = name(Some(&folder.0.join("nowhere")));
    assert!(matches!(missing, Err(LoadError::Damaged(why)) if why.contains("does not exist")));
    let other = folder.0.join("letter.txt");
    std::fs::write(&other, "Dear Ana").unwrap();
    assert!(matches!(name(Some(&other)), Err(LoadError::Damaged(why)) if !why.is_empty()));

    // A damaged pack is said to be one and nothing else is opened instead.
    let half = [plain.clone(), appendix(&pack)[pack.len() / 2..].to_vec()].concat();
    std::fs::write(&program, half).unwrap();
    assert!(matches!(name(None), Err(LoadError::Damaged(_))));
    std::fs::write(&program, plain).unwrap();
    let place = resources.join("project.pack");
    let mut pack = std::fs::read(&place).unwrap();
    let middle = pack.len() / 2;
    pack.truncate(middle);
    std::fs::write(&place, pack).unwrap();
    assert!(matches!(name(None), Err(LoadError::Damaged(_))));
}

#[test]
fn a_window_without_a_project_says_what_to_do() {
    let text = LoadError::None.to_string();
    let mut window = Window {
        ui: message_app("No application yet", text).test(player_view),
    };
    window.rest();
    window
        .expect("No application yet")
        .expect("Build one with Silka Studio");
    window.picture("no-project");
}

/// A page that shows the first row of a service.
fn reading(url: &str, headers: Vec<Header>) -> Project {
    let mut project = Project::new("Reader");
    let mut page = studio_model::Page::new("home", "Home");
    let mut text = Node::new("text");
    text.id = "text".into();
    let content = "Loading {rows.loading}, {rows.count} rows, problem: {rows.error}";
    text.props.insert("text".into(), Value::text(content));
    page.root.children = vec![text];
    project.pages = vec![page];
    project.start_page = "home".into();
    project.sources = vec![DataSource::new(
        "rows",
        SourceKind::Rest(RestSource {
            base_url: url.into(),
            headers,
            operations: vec![Operation::new("List", Purpose::List, Method::Get, "/rows")],
            extra: Default::default(),
        }),
    )];
    project
}

#[test]
fn an_answer_can_not_be_larger_than_the_limit() {
    let server = Server::new(|_| {
        let long = "x".repeat(3 << 20);
        Answer::json(200, json!([{ "id": 1, "name": long }]))
    });
    let limits = Limits {
        bytes: 1 << 20,
        ..Limits::default()
    };
    let services = Services {
        limits,
        ..Services::in_memory()
    };
    let window = Window::with(reading(&server.url, Vec::new()), services);
    window.expect("0 rows").expect("1 MB").expect_not("xxxx");
    let window = Window::new(reading(&server.url, Vec::new()));
    window.expect("1 rows, problem: \"").expect_not("MB");
}

#[test]
fn a_key_never_travels_without_protection() {
    let services = Services::in_memory();
    // The address is reserved for documentation: nobody is there to answer.
    let headers = vec![Header::new("X-Key", HeaderValue::secret("weather key", ""))];
    let mut window = Window::with(reading("http://192.0.2.1", headers), services);
    window.enter("weather key", "s3cr3t").click("Continue");
    window
        .expect("https://")
        .expect("0 rows")
        .expect_not("s3cr3t");
}
