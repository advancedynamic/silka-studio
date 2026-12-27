//! Every component of the catalog, wherever it can be, on the canvas and in
//! the application, in both looks, light and dark.

mod common;

use std::cell::RefCell;
use std::rc::Rc;

use common::{load, picture, Window, HEIGHT, WIDTH};
use silka::prelude::*;
use silka::testing::Simulator;
use silka::widgets::SurfaceHandle;
use studio_model::catalog::{catalog, fits};
use studio_model::source::SampleSource;
use studio_model::{
    Align, DataSource, Edges, Layout, Node, Page, Project, Size, SourceKind, Value,
};
use studio_runtime::{page_view, Mode, Services, Session};

const LOOKS: [(studio_model::Preset, studio_model::Appearance); 4] = [
    (
        studio_model::Preset::Cupertino,
        studio_model::Appearance::Light,
    ),
    (
        studio_model::Preset::Cupertino,
        studio_model::Appearance::Dark,
    ),
    (
        studio_model::Preset::Tailwind,
        studio_model::Appearance::Light,
    ),
    (
        studio_model::Preset::Tailwind,
        studio_model::Appearance::Dark,
    ),
];

/// The example of a kind with ids, reading the people where it needs rows.
fn example(kind: &str) -> Node {
    let spec = studio_model::component(kind).unwrap();
    let mut node = spec.sample();
    let mut count = 0;
    node.walk_mut(&mut |node| {
        count += 1;
        node.id = format!("{kind}-{count}");
        let known = studio_model::component(&node.kind).unwrap();
        if known.props.iter().any(|prop| prop.key == "source") {
            node.props.insert("source".into(), "people".into());
        }
    });
    node
}

fn project_with(children: Vec<Node>) -> Project {
    let mut project = common::template("dashboard");
    let row = |name: &str, status: &str, month: &str, total: f64| {
        Value::record([
            ("name", Value::text(name)),
            (
                "email",
                Value::text(format!("{}@example.com", name.to_lowercase())),
            ),
            ("status", Value::text(status)),
            ("month", Value::text(month)),
            ("sales", Value::Number(total)),
            ("total", Value::Number(total)),
        ])
    };
    let rows = [
        row("Ana", "Active", "Jan", 12.0),
        row("Ben", "Paused", "Feb", 30.0),
        row("Chen", "Active", "Mar", 21.0),
    ];
    let rows = rows.iter().map(|row| row.as_record().unwrap().clone());
    let sample = SampleSource {
        rows: rows.collect(),
        ..Default::default()
    };
    project
        .sources
        .push(DataSource::new("people", SourceKind::Sample(sample)));
    let mut page = Page::new("kinds", "Kinds");
    page.root.children = children;
    project.pages = vec![page];
    project.start_page = "kinds".into();
    project
}

/// The first page on the canvas of the Studio.
struct Canvas {
    ui: Simulator,
    session: Session,
    surface: SurfaceHandle,
}

impl Canvas {
    fn new(project: Project, width: f32, height: f32) -> Self {
        let theme = project.theme.clone();
        let page = project.pages[0].clone();
        let found: Rc<RefCell<Option<Session>>> = Rc::default();
        let keep = found.clone();
        let surface = SurfaceHandle::new();
        let handle = surface.clone();
        let ui = app("Canvas")
            .preset(match theme.preset {
                studio_model::Preset::Cupertino => Preset::Cupertino,
                studio_model::Preset::Tailwind => Preset::Tailwind,
            })
            .appearance(match theme.appearance {
                studio_model::Appearance::Dark => Appearance::Dark,
                _ => Appearance::Light,
            })
            .provide(move |rt| {
                let session = Session::new(rt, load(project), Mode::Design);
                *keep.borrow_mut() = Some(session.clone());
                session
            })
            .test(move |cx| {
                let session = cx.env::<Session>().unwrap();
                // Not active, so that clicks reach the components: they must do
                // nothing by themselves.
                design_surface(page_view(cx, &session, &page))
                    .active(false)
                    .handle(&handle)
                    .content_constraints(BoxConstraints::new(width, width, height, f32::INFINITY))
                    .into()
            })
            .size(width, height);
        let session = found.borrow().clone().unwrap();
        let mut canvas = Self {
            ui,
            session,
            surface,
        };
        canvas.ui.advance(30);
        canvas
    }

    fn reveal(&mut self, id: Option<&str>) {
        self.session.reveal(id.map(Into::into));
        self.ui.advance(60);
    }

    fn bounds(&self, id: &str) -> Option<silka::paint::Rect> {
        self.surface.rect(id)
    }
}

#[test]
fn every_kind_is_drawn_in_every_look() {
    let tops = ["page", "tab", "dialog"];
    for spec in catalog() {
        if tops.contains(&spec.kind) {
            continue;
        }
        for (preset, appearance) in LOOKS {
            let mut project = project_with(vec![example(spec.kind)]);
            project.theme.preset = preset;
            project.theme.appearance = appearance;
            let window = Window::new(project.clone());
            window
                .expect_not("cannot be shown")
                .expect_not("cannot show");
            let canvas = Canvas::new(project, WIDTH, HEIGHT);
            let id = format!("{}-1", spec.kind);
            let there = canvas
                .bounds(&id)
                .unwrap_or_else(|| panic!("{} is missing", spec.kind));
            assert!(there.size.height.is_finite(), "{}", spec.kind);
            if spec.kind != "spacer" {
                assert!(
                    there.size.width >= 1.0 && there.size.height >= 1.0,
                    "{} has no size: {there:?}",
                    spec.kind
                );
            }
            let dump = canvas.ui.access_dump();
            assert!(!dump.contains("cannot be shown"), "{}", spec.kind);
        }
    }
}

/// Everything in everything, as wide and as high as its content or its room.
/// Nothing may fail, be endless or stick out of its container.
#[test]
fn every_kind_fits_in_every_container() {
    let containers = [
        "row", "column", "grid", "card", "split", "tab", "scroll", "list", "dialog",
    ];
    let mut tried = 0;
    for container in containers {
        for spec in catalog() {
            for size in [Size::Hug, Size::Fill] {
                let mut child = example(spec.kind);
                child.layout.width = size;
                child.layout.height = size;
                let mut around = Node::new(container);
                around.id = "around".into();
                around.layout.width = Size::Fill;
                around.props.insert("source".into(), "people".into());
                if fits(container, spec.kind).is_err() {
                    continue;
                }
                tried += 1;
                around.children = vec![child];
                let mut root = vec![around];
                if container == "tab" {
                    let mut tabs = Node::new("tabs");
                    tabs.id = "tabs".into();
                    tabs.layout.width = Size::Fill;
                    tabs.children = root;
                    root = vec![tabs];
                }
                let what = format!("{} in {container}, {size:?}", spec.kind);
                let mut project = project_with(root);
                if container == "dialog" {
                    let around = &mut project.pages[0].root.children[0];
                    around.props.insert("open".into(), true.into());
                }
                let window = Window::new(project.clone());
                assert!(!window.shows("cannot be shown"), "{what}");
                let mut canvas = Canvas::new(project, WIDTH, HEIGHT);
                let id = format!("{}-1", spec.kind);
                canvas.reveal(Some(&id));
                let inner = canvas.bounds(&id);
                let inner = inner.unwrap_or_else(|| panic!("{what} is missing"));
                let outer = canvas.bounds("around").unwrap();
                assert!(
                    inner.min_x() >= outer.min_x() - 0.5 && inner.max_x() <= outer.max_x() + 0.5,
                    "{what}: {inner:?} in {outer:?}"
                );
                assert!(inner.size.height < 5000.0, "{what}: {inner:?}");
            }
        }
    }
    assert!(tried > 500, "{tried}");
}

#[test]
fn an_empty_container_can_be_seen_and_hit() {
    for kind in [
        "row", "column", "grid", "card", "split", "tabs", "scroll", "list",
    ] {
        let mut node = Node::new(kind);
        node.id = "empty".into();
        let canvas = Canvas::new(project_with(vec![node]), 600.0, 400.0);
        let there = canvas.bounds("empty").unwrap();
        assert!(
            there.size.width >= 60.0 && there.size.height >= 20.0,
            "{kind}: {there:?}"
        );
    }
}

/// All kinds on a few pages, to look at.
#[test]
fn pictures_of_all_kinds() {
    let groups: [(&str, &[&str]); 5] = [
        (
            "inputs",
            &[
                "text_field",
                "text_area",
                "number_field",
                "checkbox",
                "switch",
                "radio",
                "select",
                "combo_box",
                "slider",
                "date_picker",
                "file_picker",
            ],
        ),
        (
            "texts",
            &[
                "heading",
                "text",
                "badge",
                "link",
                "button",
                "icon_button",
                "alert",
                "progress",
                "spinner",
                "menu_button",
                "breadcrumb",
                "pagination",
                "icon",
                "image",
                "divider",
                "stat",
            ],
        ),
        ("charts", &["line_chart", "bar_chart", "pie_chart", "gauge"]),
        ("lists", &["table", "list"]),
        ("areas", &["card", "split", "tabs", "scroll", "grid"]),
    ];
    for (name, kinds) in groups {
        let mut grid = Node::new("grid");
        grid.id = "grid".into();
        grid.layout = Layout {
            width: Size::Fill,
            gap: 5.0,
            ..Layout::default()
        };
        grid.children = kinds.iter().map(|kind| example(kind)).collect();
        for (preset, appearance) in [LOOKS[0], LOOKS[3]] {
            let mut project = project_with(vec![grid.clone()]);
            project.theme.preset = preset;
            project.theme.appearance = appearance;
            let mut window = Window::sized(project.clone(), Services::in_memory(), 900.0, 700.0);
            window.picture(&format!("kinds-{name}-{preset:?}-{appearance:?}"));
            if preset == studio_model::Preset::Cupertino {
                let mut canvas = Canvas::new(project, 900.0, 700.0);
                picture(&mut canvas.ui, &format!("kinds-{name}-canvas"));
            }
        }
    }
}

/// The canvas shows the dialog somebody works on, and does nothing else.
#[test]
fn the_canvas_shows_a_dialog_and_runs_nothing() {
    let mut project = common::template("admin");
    project.pages.rotate_left(1);
    assert_eq!(project.pages[0].id, "customers");
    let mut canvas = Canvas::new(project, WIDTH, HEIGHT);
    assert!(canvas.ui.access_dump().contains("ana@example.com"));
    let save = "customers-save_button";
    assert!(canvas.bounds(save).is_none(), "the dialog is closed");
    canvas.reveal(Some(save));
    assert!(canvas.bounds(save).is_some());
    picture(&mut canvas.ui, "canvas-dialog");
    let place = canvas.surface.window_rect(save).unwrap().center();
    canvas.ui.click(place);
    canvas.ui.advance(60);
    assert!(canvas.bounds(save).is_some(), "a click closed the dialog");
    assert!(!canvas.ui.access_dump().contains("Fill this in"));
    canvas.reveal(None);
    assert!(canvas.bounds(save).is_none());
}

#[test]
fn a_damaged_component_is_a_box_and_the_rest_stays() {
    let mut unknown = Node::new("hologram");
    unknown.id = "a".into();
    let mut wrong = Node::new("text");
    wrong.id = "b".into();
    wrong
        .props
        .insert("text".into(), Value::formula("nobody.knows + ("));
    let mut good = Node::new("text");
    good.id = "c".into();
    good.props.insert("text".into(), "Still here".into());
    for align in [Align::Start, Align::Stretch] {
        let mut project = project_with(vec![unknown.clone(), wrong.clone(), good.clone()]);
        project.pages[0].root.layout.align = align;
        project.pages[0].root.layout.padding = Edges::all(-3.0);
        Window::new(project.clone())
            .expect("cannot show “hologram”")
            .expect("Still here");
        let canvas = Canvas::new(project, 300.0, 200.0);
        assert!(canvas.ui.access_dump().contains("Still here"));
    }
}
