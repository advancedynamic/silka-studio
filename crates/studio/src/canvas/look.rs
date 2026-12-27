//! What the page looks like: the session that draws it, its theme, and the line
//! above it.

use silka::core::access::AccessRole;
use silka::core::tree::ViewTag;
use silka::paint::{Color, Insets};
use silka::prelude::*;
use studio_model::catalog;
use studio_model::document::{Node, NodeId, Project};
use studio_model::language::language_title;
use studio_runtime::{LoadedProject, Mode, Session};

use crate::area::{area, Press};
use crate::kit::*;
use crate::studio::{node_title, Studio};

/// The theme of a project, where `follow` is what the computer is set to.
pub(crate) fn theme_of(project: &Project, follow: Appearance) -> Theme {
    let own = &project.theme;
    let theme = Theme::new(
        match own.preset {
            studio_model::Preset::Cupertino => Preset::Cupertino,
            studio_model::Preset::Tailwind => Preset::Tailwind,
        },
        match own.appearance {
            studio_model::Appearance::Light => Appearance::Light,
            studio_model::Appearance::Dark => Appearance::Dark,
            studio_model::Appearance::System => follow,
        },
    );
    let accent = own.accent.as_deref();
    match accent.and_then(studio_model::style::parse_hex) {
        Some(accent) => theme.with_accent(Color::hexa(accent)),
        None => theme,
    }
}

pub(super) fn holds_children(node: &Node) -> bool {
    catalog::component(&node.kind).is_some_and(|spec| spec.is_container())
}

/// The room inside the edge of a container, as the runtime works it out.
pub(super) fn padding(theme: &Theme, node: &Node) -> Insets {
    let edges = node.layout.padding;
    let steps = |steps: f64| theme.space(steps.max(0.0) as f32);
    Insets {
        top: steps(edges.top),
        right: steps(edges.right),
        bottom: steps(edges.bottom),
        left: steps(edges.left),
    }
}

/// The components that a condition can hide. The same ones are pale in the
/// layers.
pub(super) fn only_sometimes(root: &Node) -> Vec<ViewTag> {
    let mut found = Vec::new();
    root.walk(&mut |node| {
        if node.visible_when.is_some() {
            found.push(ViewTag::from(&node.id));
        }
    });
    found
}

impl Studio {
    /// The session that draws the page, up to date with the project. Read while
    /// building, before the page is.
    pub(super) fn shown_session(&self) -> Option<Session> {
        let folder = self.folder.get().unwrap_or_default();
        let project = self.read(Project::clone)?;
        let loaded = LoadedProject { project, folder };
        let number = self.session.get();
        let mut held = self.canvas.session.borrow_mut();
        if let Some((_, session)) = held.as_ref().filter(|(of, _)| *of == number) {
            session.set_project(loaded);
            // The main one, unless another one is chosen.
            let main = self.read(|p| p.languages.main.clone()).unwrap_or_default();
            let _ = session.speak(&self.shown_language().unwrap_or(main));
            return Some(session.clone());
        }
        let rt = silka::core::signals::Runtime::current()?;
        let session = Session::new(&rt, loaded, Mode::Design);
        *self.canvas.opened.borrow_mut() = None;
        *held = Some((number, session.clone()));
        Some(session)
    }

    pub(super) fn project_theme(&self) -> Theme {
        let own = active_theme();
        let follow = self.canvas.appearance.get().unwrap_or(own.appearance);
        self.read(|project| theme_of(project, follow))
            .unwrap_or(own)
    }

    pub(super) fn title_of(&self, tag: &ViewTag) -> Option<String> {
        self.peek_page(|_, page| {
            if page.root.id == tag.as_str() {
                Some(page.name.clone())
            } else {
                page.root.find(tag.as_str()).map(node_title)
            }
        })?
    }

    /// Opens the tab or dialog around the main component on the canvas.
    pub(super) fn show_selected(&self) {
        let main = self.selection.with(|s| s.last().cloned());
        self.revision.get();
        let Some((around, is_dialog, there)) = self.peek_page(|_, page| {
            let path = main.map(|id| page.root.path_to(&id)).unwrap_or_default();
            let hides = |node: &&Node| matches!(node.kind.as_str(), "tab" | "dialog");
            let around = path.iter().copied().rev().find(hides);
            let old = self.canvas.opened.borrow().clone();
            let path = old.map(|id| page.root.path_to(&id)).unwrap_or_default();
            (
                around.map(|node| node.id.clone()),
                path.iter().any(|node| node.kind == "dialog"),
                !path.is_empty(),
            )
        }) else {
            return;
        };
        // A tab stays open when something else is selected; a dialog would be
        // in the way.
        if around.is_none() && there && !is_dialog {
            return;
        }
        let mut opened = self.canvas.opened.borrow_mut();
        if *opened != around {
            opened.clone_from(&around);
            if let Some((_, session)) = &*self.canvas.session.borrow() {
                session.reveal(around);
            }
        }
    }

    /// The dialog that lies over the page.
    pub(super) fn open_dialog(&self) -> Option<NodeId> {
        let opened = self.canvas.opened.borrow().clone()?;
        self.peek_page(|_, page| {
            let path = page.root.path_to(&opened);
            let dialog = path.iter().find(|node| node.kind == "dialog");
            dialog.map(|node| node.id.clone())
        })?
    }

    /// The line above the page: what it is, and what else can be shown of it.
    pub(super) fn caption(&self) -> View {
        let (width, height) = self.canvas_size();
        let selection = self.selection.get();
        let Some((name, dialogs, follows)) = self.read_page(|project, page| {
            let mut dialogs = Vec::new();
            page.root.walk(&mut |node| {
                if node.kind == "dialog" {
                    let around = selection.last().is_some_and(|id| node.find(id).is_some());
                    dialogs.push((node.id.clone(), node_title(node), around));
                }
            });
            let follows = project.theme.appearance == studio_model::Appearance::System;
            (page.name.clone(), dialogs, follows)
        }) else {
            return gap(0.0, 0.0);
        };
        let small_tool = |label: String, words: String, on: bool| {
            let t = active_theme();
            let inside = high(16.0, pad_sides(small(words).role(AccessRole::Container)));
            let tool = area(label, inside)
                .radius(3.0)
                .border(line_color(&t))
                .toggled(on);
            if on {
                let fill = chosen_color(&t);
                tool.colors(fill, fill, fill)
            } else {
                tool
            }
        };
        let mut parts: Vec<View> =
            vec![
                small(format!("{name}  {} × {}", width.round(), height.round()))
                    .role(AccessRole::Label)
                    .into(),
            ];
        if self.own_frame().is_some() {
            let studio = self.clone();
            parts.push(
                small_tool(
                    "Back to the size of the window".into(),
                    "Reset".into(),
                    false,
                )
                .on_press(move |_| studio.reset_frame())
                .into(),
            );
        }
        for (id, title, on) in dialogs {
            let studio = self.clone();
            parts.push(
                small_tool(format!("Edit the dialog {title}"), title, on)
                    .key(id.clone())
                    .on_press(move |_| {
                        studio.select(if on { Vec::new() } else { vec![id.clone()] });
                        studio.focus_on("canvas");
                    })
                    .into(),
            );
        }
        if follows {
            let dark = self.project_theme().appearance.is_dark();
            let studio = self.clone();
            let words = if dark { "Dark" } else { "Light" };
            parts.push(
                small_tool("Show the page in the dark look".into(), words.into(), dark)
                    .on_press(move |_| {
                        studio.canvas.appearance.set(Some(if dark {
                            Appearance::Light
                        } else {
                            Appearance::Dark
                        }));
                    })
                    .into(),
            );
        }
        let several = self.read(|p| !p.languages.others.is_empty()) == Some(true);
        if several {
            let written = self.read(|p| p.languages.main.clone()).unwrap_or_default();
            let shown = self.shown_language();
            let title = language_title(shown.as_ref().unwrap_or(&written)).to_string();
            let studio = self.clone();
            parts.push(
                small_tool("Language of the page".into(), title, shown.is_some())
                    .on_down()
                    .on_press(move |press: Press| {
                        let own = studio.clone();
                        studio.popup_under(press.rect, studio.language_menu(), move |id: &str| {
                            own.pick_language(id);
                        });
                    })
                    .into(),
            );
        }
        high(21.0, row(parts).spacing(6.0).cross(CrossAlign::Start))
    }
}

fn pad_sides(child: impl Into<View>) -> View {
    silka::core::view::pad(edges(0.0, 4.0, 0.0, 4.0), child).into()
}
