//! The window itself.
//!
//! It is put together here and not by `App::run` of the framework, because
//! [`Host`] needs the runtime after every frame and that one does not hand it
//! out. As soon as the framework has such a hook, most of this file can go.

use std::cell::RefCell;
use std::rc::Rc;

use silka::core::signals::Signal;
use silka::core::{AppRuntime, ScaleFactor};
use silka::platform::{self, AccentSource, FileStore, WindowConfig};
use silka::prelude::*;
use silka::widgets::{active_images, install_fonts, Fonts};
use silka::ThemeChoice;

use crate::commands::menubar;
use crate::files::{Next, Pick};
use crate::host::{Host, SystemClipboard};
use crate::shell::{self, BAR};
use crate::studio::{Places, Studio};

const TITLE: &str = "Silka Studio";

/// The application without a window: the same for the real one and for tests.
pub fn app(places: Places) -> silka::App {
    silka::app(TITLE)
        .size(1440.0, 900.0)
        .provide(move |rt| Studio::new(rt, places))
}

/// Opens the window and returns when it is closed.
pub fn run(places: Places) -> silka::Result {
    let fonts = Fonts::default();
    install_fonts(&fonts);
    let folder = std::env::args_os().nth(1).map(std::path::PathBuf::from);
    let ui = app(places).headless(shell::view);
    let studio: Studio = ui.env().expect("app() provides the Studio");
    studio.sweep_previews();
    if let Some(folder) = folder {
        studio.open(&folder);
    } else {
        studio.offer_recovery();
    }
    let config = platform::window(TITLE)
        .size(1440.0, 900.0)
        .min_size(900.0, 560.0)
        .density(Density::Compact)
        .unified_titlebar(BAR)
        .restore_state(FileStore::for_app(TITLE))
        .menubar(menubar())
        .glyphs(fonts.shared())
        .images(active_images().shared());
    connect(config, ui, studio).run()
}

fn connect(config: WindowConfig, ui: AppRuntime, studio: Studio) -> WindowConfig {
    let inset = config.window_buttons_inset();
    let base = config.configured_theme();
    let ui = ui.with_env(move |_| inset);
    ui.tasks().notify_with(platform::wake_notifier());
    let host = Rc::new(RefCell::new(Host::new(studio.clone(), SystemClipboard)));
    let ui = Rc::new(RefCell::new(ui));

    // The event loop of the framework is only left through the close button of
    // the window. When this runs, everything is saved or dropped.
    studio.on_exit(|| std::process::exit(0));

    let (frame_ui, frame_host, frame_studio) = (ui.clone(), host.clone(), studio.clone());
    let (input_ui, input_host) = (ui.clone(), host.clone());
    let (action_ui, action_host) = (ui.clone(), host);
    let (menu_studio, quit_studio) = (studio.clone(), studio);

    config
        .on_frame(move |ctx| {
            while let Some(request) = frame_studio.take_request() {
                let mut dialog = platform::file_dialog()
                    .title(request.title)
                    .directory(request.start);
                if let Some(window) = ctx.native() {
                    dialog = dialog.parent(window.winit());
                }
                let chosen = match request.kind {
                    Pick::Folder => dialog.pick_folder(),
                    Pick::Image => dialog
                        .filter("Pictures", &["png", "jpg", "jpeg", "webp", "gif", "svg"])
                        .pick_file(),
                    Pick::File(name, endings) => dialog.filter(name, endings).pick_file(),
                };
                if let Some(path) = chosen {
                    (request.then)(path);
                }
            }
            let mut ui = frame_ui.borrow_mut();
            let mut host = frame_host.borrow_mut();
            ui.resize(ctx.size());
            host.before_frame();
            let theme = window_theme(&ui, *ctx.theme(), base, ctx.settings());
            ui.set_clear_color(theme.color.background);
            if let Some(signal) = ui.env::<Signal<Theme>>() {
                signal.set_if_changed(theme);
            }
            if let Some(scale) = ui.env::<Signal<ScaleFactor>>() {
                scale.set_if_changed(ScaleFactor(ctx.scale_factor() as f32));
            }
            ui.set_vsync(ctx.vsync());
            ui.set_motion(ctx.motion());
            ui.animate(silka::advance);
            if let Some(request) = ui.frame().ime {
                ctx.request_ime(request);
            }
            if host.after_frame(&mut ui) || !ui.is_idle() {
                ctx.request_animation_frame();
            }
            ui.scene().clone()
        })
        .on_input(move |event| {
            let mut ui = input_ui.borrow_mut();
            let mut response = ui.dispatch(event);
            if let Some(more) = input_host.borrow_mut().after_event(&mut ui) {
                response.dirty |= more.dirty;
            }
            response
        })
        .on_access_action(move |request| {
            action_host
                .borrow_mut()
                .access_action(&mut action_ui.borrow_mut(), &request);
        })
        .on_access(move || ui.borrow().access_tree())
        .on_menu(move |activation| {
            menu_studio.run(activation.id().as_str());
            silka::core::scheduler::Dirty::PAINT
        })
        .on_quit(move |quit| {
            if quit_studio.peek_dirty() && quit.reason().can_cancel() {
                quit.cancel();
                quit_studio.leave(Next::Quit);
            } else {
                quit_studio.stop_everything();
            }
        })
}

/// The theme of the window with what the user chose in the View menu over it.
fn window_theme(
    ui: &AppRuntime,
    system: Theme,
    base: Theme,
    settings: platform::SystemSettings,
) -> Theme {
    let choice = ui
        .env::<Signal<ThemeChoice>>()
        .map(|choice| choice.peek())
        .unwrap_or_default();
    match choice.appearance {
        Some(appearance) if appearance != system.appearance => {
            settings.apply(base.with_appearance(appearance), AccentSource::System)
        }
        _ => system,
    }
}
