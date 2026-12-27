//! Pages in small, for the templates on the start screen.

use std::path::PathBuf;

use silka::core::view::with_theme;
use silka::prelude::*;
use studio_model::document::Project;
use studio_runtime::{LoadedProject, Mode, Session};

use crate::canvas::theme_of;
use crate::kit::*;

/// Wider than this the words are too small to see that they are words.
const WIDEST: f32 = 860.0;

/// The start page as the application will look, only smaller.
pub fn miniature(project: &Project, width: f32, height: f32) -> View {
    let project = project.clone();
    component(format!("picture of {}", project.name), move |cx| {
        let session = use_signal(|| {
            let loaded = LoadedProject {
                project: project.clone(),
                folder: PathBuf::new(),
            };
            Session::new(cx.runtime(), loaded, Mode::Design)
        })
        .peek();
        let theme = theme_of(&project, active_theme().appearance);
        let Some(page) = project.page(&project.start_page) else {
            return gap(width, height);
        };
        let page_width = (project.window.width as f32).min(WIDEST);
        let zoom = width / page_width;
        let content = with_theme(theme, || studio_runtime::page_view(cx, &session, page));
        let room = BoxConstraints::new(page_width, page_width, height / zoom, f32::INFINITY);
        let page = design_surface(content)
            .active(false)
            .zoom(zoom)
            .content_constraints(room);
        sized(
            width,
            height,
            stack([crate::area::picture(page)])
                .expand()
                .background(theme.color.background),
        )
    })
}
