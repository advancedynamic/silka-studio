//! The whole application: the menu, the pages, and what lies above them.

use silka::core::app::BuildCtx;
use silka::core::signals::{untracked, use_signal};
use silka::core::view::{fixed, pad};
use silka::paint::Insets;
use silka::prelude::*;
use silka::theme::ControlToken;
use studio_model::{Navigation, Page, PageId, Project};

use crate::actions::Run;
use crate::live::Wanted;
use crate::project::LoadedProject;
use crate::services::Services;
use crate::session::{put, Mode, Place, Session};
use crate::view::overlays::{layers, message_view, secrets_view};
use crate::view::page_body;

/// The whole application in a window: menu, page, dialogs and messages.
pub fn app_view(cx: &BuildCtx, session: &Session) -> View {
    session.attach(cx);
    let missing = session.0.missing.get();
    let s = session.clone();
    layers(session, move || {
        let s = s.clone();
        if missing.is_empty() || s.is_design() {
            component("window", move |_| window(&s))
        } else {
            let missing = missing.clone();
            component("missing keys", move |_| secrets_view(&s, &missing))
        }
    })
}

fn window(session: &Session) -> View {
    let loaded = session.project();
    let project = &loaded.project;
    let current = session.current_page();
    let selected = use_signal(|| current.clone());
    put(selected, current.clone());
    let menu: Vec<&Page> = project
        .pages
        .iter()
        .filter(|page| session.in_menu(page))
        .collect();
    let body = page_of(session, &current);
    let open = {
        let session = session.clone();
        move |id: PageId| choose(&session, &id)
    };
    match project.navigation {
        // Two components, because a sidebar remembers whether it is folded.
        Navigation::Sidebar if menu.is_empty() => {
            let session = session.clone();
            component("window without a menu", move |cx| {
                let title = title_of(&session.project().project);
                let page = page_of(&session, &session.current_page());
                scaffold(cx, title).body(page).into()
            })
        }
        Navigation::Sidebar => {
            let session = session.clone();
            component("window with a menu", move |cx| {
                with_sidebar(cx, &session, selected)
            })
        }
        Navigation::Tabs if menu.len() > 1 => {
            let t = active_theme();
            let ids: Vec<PageId> = menu.iter().map(|page| page.id.clone()).collect();
            let now = selected.get();
            let height = t.control_of(ControlToken::Lg);
            let bar = tabs(menu.iter().map(|page| tab(&page.name).key(page.id.clone())))
                .segmented()
                .label("Pages")
                .selected(ids.iter().position(|id| *id == now).unwrap_or(usize::MAX))
                .on_select(move |index| {
                    if let Some(id) = ids.get(index) {
                        open(id.clone());
                    }
                });
            let bar = row([constrained(
                BoxConstraints::new(0.0, f32::INFINITY, 0.0, height),
                bar,
            )])
            .main(MainAlign::Center);
            column([
                pad(Insets::symmetric(t.space(4.0), t.space(2.0)), bar).into(),
                divider().into(),
                View::from(expanded(body)),
            ])
            .cross(CrossAlign::Stretch)
            .background(t.color.background)
            .into()
        }
        _ => stack([body])
            .expand()
            .background(active_theme().color.background)
            .into(),
    }
}

/// The content for a page. A component for each, so that a page starts at its
/// top.
fn page_of(session: &Session, id: &PageId) -> View {
    let (session, id) = (session.clone(), id.clone());
    component(format!("body {id}"), move |_| body(&session, &id))
}

fn with_sidebar(cx: &BuildCtx, session: &Session, selected: Signal<PageId>) -> View {
    let loaded = session.project();
    let project = &loaded.project;
    let current = session.current_page();
    // The application has its name above the menu, the page above its content.
    let page = project.page(&current).map(|page| page.name.clone());
    let frame = scaffold(cx, page.unwrap_or_default());
    let open = {
        let session = session.clone();
        move |id: PageId| choose(&session, &id)
    };
    let mut items = navigation(selected)
        .heading(title_of(project))
        .label("Pages")
        .on_select(open);
    for page in &project.pages {
        if !session.in_menu(page) {
            continue;
        }
        items = items.item(page.id.clone(), &page.name);
        if let Some(symbol) = page.icon.as_deref().and_then(icon_named) {
            items = items.icon(symbol);
        }
    }
    frame.sidebar(items).body(page_of(session, &current)).into()
}

fn icon_named(name: &str) -> Option<IconName> {
    IconName::ALL
        .iter()
        .find(|icon| icon.name() == name)
        .copied()
}

/// Somebody clicked a page in the menu.
fn choose(session: &Session, id: &str) {
    session.0.hops.set(0);
    if let Err(why) = session.go(id, true) {
        session.say(why, studio_model::Tone::Error);
    }
}

fn body(session: &Session, id: &PageId) -> View {
    let loaded = session.project();
    let Some(page) = loaded.project.page(id) else {
        return message_view(
            IconName::Info,
            "There is no page to show",
            "Add a page in Silka Studio, and choose it as the first page.",
        );
    };
    // The roles can change while the page is open.
    if !session.has_role(page) {
        return message_view(
            IconName::User,
            "This page is not open to you",
            "Ask the person who manages this application, or choose another page.",
        );
    }
    page_body(session, page)
}

/// Draws nothing. It lives as long as the window, loads the data somebody
/// looks at, and runs the actions of a page that was just opened.
pub(crate) fn loader(session: &Session) -> View {
    let _ = session.0.wanted_signal.get();
    let ready = session.0.missing.with(Vec::is_empty);
    if !session.is_design() && ready {
        session.reload_changed();
        let opened = session.newly_opened();
        untracked(|| {
            while let Some(wanted) = session.next_wanted() {
                match wanted {
                    Wanted::Source(name) => session.load(&name, |_| {}),
                    Wanted::Live(live, pause) => session.load_live(&live, pause),
                }
            }
            if let Some(id) = opened {
                welcome(session, &id);
            }
        });
    }
    fixed(0.0, 0.0).into()
}

fn welcome(session: &Session, id: &PageId) {
    let loaded = session.project();
    let Some(page) = loaded.project.page(id) else {
        return;
    };
    let sheet = session.sheet(page);
    let place = Place::of(sheet.clone());
    let open: Vec<_> = sheet
        .dialogs()
        .filter(|part| {
            let open = session.prop(part, &place, "open");
            studio_model::formula::truthy(&open)
        })
        .map(|part| part.id.clone())
        .collect();
    for id in open {
        if let Err(failure) = session.open_dialog(&sheet, &id) {
            session.say(failure.message, studio_model::Tone::Error);
        }
    }
    if session.has_role(page) && !page.on_open.is_empty() {
        Run::new(session, place, std::rc::Rc::new(page.on_open.clone())).go();
    }
}

fn title_of(project: &Project) -> String {
    match &project.window.title {
        Some(title) if !title.is_empty() => title.clone(),
        _ => project.name.clone(),
    }
}

// -- the player -------------------------------------------------------------

/// A window for a project, with its look, its size and its title. Run it with
/// [`player_view`]: `player(project).run(player_view)`.
pub fn player(project: LoadedProject) -> App {
    let services = Services::system(&project.project.id);
    player_with(project, services)
}

/// [`player`] with other services: for tests, and for a preview that must not
/// touch the data of the finished application.
pub fn player_with(project: LoadedProject, services: Services) -> App {
    player_on(project, services, None)
}

/// [`player_with`] on a certain page, when it still exists.
pub fn player_on(project: LoadedProject, services: Services, page: Option<&str>) -> App {
    let page = page.map(str::to_string);
    let settings = &project.project;
    let window = settings.window.clone();
    let theme = settings.theme.clone();
    let mut application = app(title_of(settings))
        .size(window.width as f32, window.height as f32)
        .min_size(window.min_width as f32, window.min_height as f32)
        .preset(match theme.preset {
            studio_model::Preset::Cupertino => Preset::Cupertino,
            studio_model::Preset::Tailwind => Preset::Tailwind,
        })
        .window(|w| w.resizable(window.resizable));
    application = match theme.appearance {
        studio_model::Appearance::Light => application.appearance(Appearance::Light),
        studio_model::Appearance::Dark => application.appearance(Appearance::Dark),
        studio_model::Appearance::System => application,
    };
    let accent = theme
        .accent
        .as_deref()
        .and_then(studio_model::style::parse_hex);
    if let Some(accent) = accent {
        application = application.accent(silka::paint::Color::hexa(accent));
    }
    if settings.navigation == Navigation::Sidebar {
        application = application.merged_title_bar();
    }
    if let Some(png) = settings
        .icon
        .as_deref()
        .and_then(|path| project.asset(path))
    {
        application = application.icon(png);
    }
    application.provide(move |rt| {
        let session = Session::with_services(rt, project, Mode::Run, services);
        if let Some(page) = page {
            // A page for other people, or one that is gone: the first one it is.
            let _ = session.open_page(&page);
        }
        session
    })
}

/// What a window without a project says.
#[derive(Clone)]
struct Message {
    title: String,
    text: String,
}

/// A window that only says something, for when there is no project to show.
/// Run it with [`player_view`].
pub fn message_app(title: impl Into<String>, text: impl Into<String>) -> App {
    let message = Message {
        title: title.into(),
        text: text.into(),
    };
    app("Silka")
        .size(560.0, 360.0)
        .min_size(400.0, 260.0)
        .provide(move |_| message)
}

/// The content of a window made by [`player`] or [`message_app`].
pub fn player_view(cx: &BuildCtx) -> View {
    if let Some(session) = cx.env::<Session>() {
        return app_view(cx, &session);
    }
    let message = cx.env::<Message>().unwrap_or(Message {
        title: "Nothing to show".into(),
        text: String::new(),
    });
    stack([message_view(IconName::Info, &message.title, &message.text)])
        .expand()
        .background(active_theme().color.background)
        .into()
}
