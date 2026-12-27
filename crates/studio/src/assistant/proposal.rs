//! The proposal in the place of the canvas: the page as it would be, with what
//! is new or different marked. It is drawn from a copy of the project, and the
//! page cannot be changed here.

use std::rc::Rc;

use silka::core::app::component_with;
use silka::core::signals::Runtime;
use silka::core::view::{align, pad, tagged, with_theme};
use silka::paint::Insets;
use silka::prelude::*;
use silka::widgets::design_surface::SurfaceMarks;
use silka::widgets::menu::item;
use studio_runtime::{LoadedProject, Mode, Session};

use super::panel::decision;
use super::Shown;
use crate::canvas::{canvas, theme_of};
use crate::kit::*;
use crate::studio::{node_title, BottomTab, Studio};

/// The middle of the window.
pub(crate) fn page_or_proposal(cx: &BuildCtx) -> View {
    let studio: Studio = cx.expect_env();
    let Some(shown) = studio.assistant.shown.get() else {
        return component("canvas", canvas);
    };
    let before = studio.assistant.before.get();
    stretched([
        strip(&studio, &shown, before),
        divider().color_raw(line_color(&active_theme())).into(),
        expanded(if before {
            component("canvas", canvas)
        } else {
            component("proposed", proposed)
        })
        .into(),
    ])
}

fn strip(studio: &Studio, shown: &Rc<Shown>, before: bool) -> View {
    let t = active_theme();
    let turn = studio.clone();
    let tabs = choices(
        "What the page shows",
        &[(false, "Proposal"), (true, "As it is now")],
        before,
        move |before| {
            turn.assistant.before.set(before);
        },
    );
    let mut parts = vec![wide(190.0, tabs)];
    if !before {
        let id = studio.assistant.page.get();
        let name = shown
            .proposal
            .project
            .page(&id)
            .map(|page| page.name.clone())
            .unwrap_or_default();
        let (own, open) = (shown.clone(), studio.clone());
        let pages = popup_button(
            studio,
            "Page of the proposal",
            body(&name),
            &name,
            move || {
                let touched = &own.proposal.touched;
                own.proposal
                    .project
                    .pages
                    .iter()
                    .map(|page| {
                        let changed = touched.iter().any(|(id, _)| *id == page.id);
                        let title = if changed {
                            format!("{} (changed)", page.name)
                        } else {
                            page.name.clone()
                        };
                        item(page.id.as_str(), title).radio(page.id == id).into()
                    })
                    .collect()
            },
            move |id| {
                open.assistant.page.set(id.to_string());
            },
        );
        parts.push(wide(150.0, pages));
    }
    parts.push(expanded(gap(0.0, 0.0)).into());
    parts.push(decision(studio));
    stack([crate::area::filled(pad(
        edges(0.0, 10.0, 0.0, 10.0),
        line(36.0, 8.0, parts),
    ))])
    .background(panel_color(&t))
    .into()
}

impl Studio {
    /// The session that draws the proposal.
    fn proposed_session(&self, shown: &Shown) -> Option<Session> {
        let mut held = self.assistant.session.borrow_mut();
        if let Some((_, session)) = held.as_ref().filter(|(of, _)| *of == shown.number) {
            return Some(session.clone());
        }
        let loaded = LoadedProject {
            project: shown.proposal.project.clone(),
            folder: self.folder.peek().unwrap_or_default(),
        };
        let session = Session::new(&Runtime::current()?, loaded, Mode::Design);
        *held = Some((shown.number, session.clone()));
        Some(session)
    }

    fn proposed_marks(&self, shown: &Shown) -> SurfaceMarks {
        let page = self.assistant.page.get();
        let is_new = |id: &str| self.peek(|project| project.node(id).is_none()) == Some(true);
        let marks = shown
            .proposal
            .touched
            .iter()
            .filter(|(on, _)| *on == page)
            .map(|(_, node)| {
                let words = if is_new(node) { "New" } else { "Changed" };
                selected(node).name(words).resizable(false)
            });
        SurfaceMarks::new().selection(marks)
    }
}

fn proposed(cx: &BuildCtx) -> View {
    let studio: Studio = cx.expect_env();
    let t = active_theme();
    let page = studio.assistant.page.get();
    let zoom = studio.zoom.get();
    let device = studio.device.get();
    let Some((shown, session)) = studio
        .assistant
        .shown
        .get()
        .and_then(|shown| Some((shown.clone(), studio.proposed_session(&shown)?)))
    else {
        return gap(0.0, 0.0);
    };
    let project = &shown.proposal.project;
    let (width, height) = device.size(project);
    let theme = theme_of(project, t.appearance);
    let content = with_theme(theme, || {
        component_with(
            "proposed page",
            (shown.number, page.clone()),
            move |cx| match session.project().project.page(&page) {
                Some(page) => studio_runtime::page_view(cx, &session, page),
                None => gap(0.0, 0.0),
            },
        )
    });
    let (marks, named) = (studio.clone(), shown.clone());
    let surface = design_surface(content)
        .label("Page of the proposal")
        .zoom(zoom)
        .content_constraints(BoxConstraints::new(width, width, height, f32::INFINITY))
        .describe(move |tag| {
            let node = named.proposal.project.node(tag.as_str());
            node.map(|(_, node)| node_title(node))
        })
        .marks(move || marks.proposed_marks(&shown));
    let paper = stack([View::from(surface)])
        .background(theme.color.background)
        .border(1.0, line_color(&t))
        .shadow(t.shadow.sm);
    let paper = wide(width * zoom + 2.0, pad(Insets::all(1.0), paper));
    let desk = align(pad(Insets::all(28.0), paper))
        .top_center()
        .shrink_wrap();
    let desk = scroll_view(
        scroll_view(desk)
            .horizontal()
            .fill_viewport()
            .focusable(false),
    )
    .fill_viewport()
    .focusable(false);
    tagged(
        "desk",
        stack([View::from(desk)])
            .expand()
            .clip()
            .background(desk_color(&t)),
    )
}

/// The buttons for the problems that are listed below the page.
pub(crate) fn help_with_problems(studio: &Studio) -> Option<View> {
    if studio.bottom_tab.get() != BottomTab::Problems {
        return None;
    }
    let found = studio.found.get();
    if found.is_empty() {
        return None;
    }
    let idle = studio.assistant.working.with(Option::is_none);
    let (fix, explain, own) = (studio.clone(), studio.clone(), found.clone());
    let fix_words = if found.len() == 1 {
        "Fix it"
    } else {
        "Fix them"
    };
    Some(
        row([
            View::from(push("Explain…", idle).on_down().on_press(move |press| {
                if let [only] = own.as_slice() {
                    explain.explain_problem(only);
                    return;
                }
                let entries = own
                    .iter()
                    .take(30)
                    .enumerate()
                    .map(|(i, problem)| item(i.to_string(), problem.message.as_str()).into())
                    .collect();
                let (studio, own) = (explain.clone(), own.clone());
                explain.popup_under(press.rect, entries, move |id| {
                    if let Some(problem) = id.parse().ok().and_then(|i: usize| own.get(i)) {
                        studio.explain_problem(problem);
                    }
                });
            })),
            push(fix_words, idle)
                .on_press(move |_| fix.fix_problems(&found))
                .into(),
        ])
        .spacing(6.0)
        .into(),
    )
}
