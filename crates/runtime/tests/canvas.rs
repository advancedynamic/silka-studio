//! On the canvas of the Studio nothing is executed: no request, no file, no
//! keychain, no browser, no dialog, whatever somebody clicks.

mod common;

use std::cell::RefCell;
use std::rc::Rc;

use common::server::{Answer, Server};
use common::{load, template};
use serde_json::json;
use silka::core::access::AccessActions;
use silka::core::input::NamedKey;
use silka::prelude::*;
use silka::testing::Simulator;
use studio_model::catalog::catalog;
use studio_model::source::{Header, HeaderValue, RestSource, TableSource};
use studio_model::{
    Action, DataSource, Field, Method, Node, Operation, Page, Project, Purpose, SourceKind, Step,
    Value, Variable, VariableKind,
};
use studio_runtime::{
    app_view, page_view, Answered, FileDialogs, Mode, OpenAsk, SaveAsk, SecretStore, Services,
    Session,
};

/// Writes down whatever is asked of the computer.
#[derive(Clone, Default)]
struct Watched(Rc<RefCell<Vec<String>>>);

impl Watched {
    fn note(&self, what: impl Into<String>) {
        self.0.borrow_mut().push(what.into());
    }
}

impl SecretStore for Watched {
    fn read(&self, name: &str) -> Result<Option<String>, String> {
        self.note(format!("read {name}"));
        Ok(None)
    }
    fn write(&self, name: &str, _: &str) -> Result<(), String> {
        self.note(format!("write {name}"));
        Ok(())
    }
    fn forget(&self, name: &str) -> Result<(), String> {
        self.note(format!("forget {name}"));
        Ok(())
    }
}

impl FileDialogs for Watched {
    fn open(&self, ask: OpenAsk, _: Answered) {
        self.note(format!("open {}", ask.title));
    }
    fn save(&self, ask: SaveAsk, _: Answered) {
        self.note(format!("save {}", ask.file_name));
    }
}

/// Every kind of component with every kind of data and action behind it.
fn everything(url: &str) -> Project {
    let mut project = template("admin");
    let mut number = 0;
    let doing = || -> Vec<Action> {
        vec![
            Step::OpenLink {
                url: "https://example.com".into(),
            }
            .into(),
            Step::Refresh {
                source: "service".into(),
            }
            .into(),
            Step::CreateRecord {
                source: "local".into(),
                values: Default::default(),
            }
            .into(),
            Step::SignOut.into(),
        ]
    };
    for (at, source) in ["service", "local"].into_iter().enumerate() {
        let mut page = Page::new(format!("all-{at}"), "All");
        page.on_open = doing();
        for spec in catalog().iter().filter(|spec| !spec.hidden) {
            if spec.parents.is_some() && spec.kind != "dialog" {
                continue;
            }
            let mut node = spec.sample();
            node.walk_mut(&mut |node| {
                number += 1;
                node.id = format!("n{number}");
                node.name = format!("part_{number}");
                let spec = studio_model::component(&node.kind).unwrap();
                if spec.props.iter().any(|prop| prop.key == "source") {
                    node.props.insert("source".into(), source.into());
                }
                for event in spec.events {
                    node.events.insert(event.key.into(), doing());
                }
            });
            page.root.children.push(node);
        }
        let mut text = Node::new("text");
        text.id = format!("text-{at}");
        text.props.insert(
            "text".into(),
            "{service.count} {local.count} {kept} {user.name}".into(),
        );
        page.root.children.push(text);
        project.pages.insert(0, page);
    }
    project.start_page = "all-0".into();
    let mut kept = Variable::new("kept", VariableKind::Text);
    kept.remember = true;
    project.variables.push(kept);
    let mut rest = RestSource {
        base_url: url.into(),
        headers: vec![Header::new("X-Key", HeaderValue::secret("key", ""))],
        ..RestSource::default()
    };
    rest.operations = vec![Operation::new("List", Purpose::List, Method::Get, "/")];
    project
        .sources
        .push(DataSource::new("service", SourceKind::Rest(rest)));
    let mut local = DataSource::new(
        "local",
        SourceKind::Table(TableSource {
            table: "local".into(),
            ..TableSource::default()
        }),
    );
    local.fields = vec![Field::new("name", "Name", VariableKind::Text)];
    local.sample_rows = vec![[("name".to_string(), Value::text("Example"))].into()];
    project.sources.push(local);
    project
}

fn poke(ui: &mut Simulator) -> usize {
    let mut count = 0;
    let places: Vec<_> = ui
        .access_tree()
        .entries()
        .iter()
        .filter(|entry| entry.node.actions.contains(AccessActions::CLICK))
        .map(|entry| entry.bounds)
        .collect();
    for place in places {
        for at in [
            place.center(),
            silka::paint::Point::new(place.origin.x + 4.0, place.center().y),
            silka::paint::Point::new(place.max_x() - 4.0, place.center().y),
        ] {
            ui.click(at);
            ui.double_click(at);
            ui.key(NamedKey::Enter);
            ui.key(NamedKey::Space);
            ui.type_text("x");
            ui.advance(2);
            count += 1;
        }
    }
    count
}

#[test]
fn the_canvas_touches_nothing_outside_of_it() {
    let server = Server::new(|_| Answer::json(200, json!([])));
    let project = everything(&server.url);
    let watched = Watched::default();
    let folder = std::env::temp_dir().join(format!("studio-canvas-{}", std::process::id()));
    let links = watched.clone();
    let services = Services {
        secrets: Rc::new(watched.clone()),
        data: Some(folder.clone()),
        open_link: Rc::new(move |url| {
            links.note(format!("link {url}"));
            Ok(())
        }),
        files: Some(Rc::new(watched.clone())),
        ..Services::in_memory()
    };
    let mut clicked = 0;
    for whole in [false, true] {
        for index in 0..project.pages.len() {
            let (shown, services) = (project.clone(), services.clone());
            let mut ui = app("Canvas")
                .provide(move |rt| Session::with_services(rt, load(shown), Mode::Design, services))
                .test(move |cx| {
                    let session = cx.env::<Session>().unwrap();
                    if whole {
                        return app_view(cx, &session);
                    }
                    let page = session.project().project.pages[index].clone();
                    page_view(cx, &session, &page)
                })
                .size(1000.0, 4000.0);
            ui.advance(5);
            let session = ui.ui().env::<Session>().unwrap();
            clicked += poke(&mut ui);
            session.reveal(Some("customers-save_button".into()));
            ui.advance(5);
            poke(&mut ui);
            assert_eq!(ui.ui().tasks().in_flight(), 0);
            // A changed project is shown and still nothing is run.
            let mut changed = project.clone();
            changed.name = "Changed".into();
            session.set_project(load(changed));
            ui.advance(5);
            assert_eq!(session.project().project.name, "Changed");
        }
    }
    assert!(clicked > 300, "{clicked}");
    assert_eq!(*watched.0.borrow(), Vec::<String>::new());
    assert!(server.seen().is_empty(), "{:?}", server.seen());
    assert!(!folder.exists());
}
