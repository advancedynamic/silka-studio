//! What is wrong in the project, with the way to the place.

use silka::core::view::pad;
use silka::prelude::*;
use studio_model::catalog;
use studio_model::{Place, Problem, Severity, Spot};

use crate::area::area;
use crate::kit::*;
use crate::studio::{node_title, BottomTab, LeftTab, RightTab, Studio};

impl Studio {
    fn place_name(&self, place: &Place) -> String {
        let page = place.page.as_ref().map(|id| self.page_name(id));
        let node = place.node.as_ref().and_then(|id| {
            self.peek(|project| project.node(id).map(|(_, node)| node_title(node)))
                .flatten()
        });
        match (page, node) {
            (Some(page), Some(node)) => format!("{page}, {node}"),
            (Some(page), None) => page,
            _ => match &place.spot {
                Spot::Variable(name) | Spot::Source(name) => name.clone(),
                Spot::Languages => "Languages".into(),
                Spot::SignIn => "Signing in".into(),
                _ => "Project".into(),
            },
        }
    }

    /// Shows the place of a problem, with the right panel open.
    pub fn show_problem(&self, problem: &Problem) {
        let place = &problem.place;
        self.go_to(place.page.as_ref(), place.node.as_ref());
        if place.node.is_some() {
            let tab = match place.spot {
                Spot::Layout => RightTab::Layout,
                Spot::Event(_) => RightTab::Actions,
                _ => RightTab::Properties,
            };
            self.open_right(tab);
            self.unfold_for(place);
        } else if place.page.is_some() {
            self.open_left(LeftTab::Pages);
        } else if matches!(place.spot, Spot::Variable(_) | Spot::Source(_)) {
            self.open_bottom(BottomTab::Data);
        } else {
            match place.spot {
                Spot::Whole => {
                    self.run("file.settings");
                }
                Spot::Languages => self.ask_languages(),
                Spot::SignIn => self.edit_sign_in(),
                _ => {}
            }
        }
    }

    /// The section with the property must not be folded away.
    fn unfold_for(&self, place: &Place) {
        let Spot::Prop(key) = &place.spot else { return };
        let kind = place.node.as_ref().and_then(|id| {
            self.peek(|project| project.node(id).map(|(_, node)| node.kind.clone()))
                .flatten()
        });
        let group = kind
            .and_then(|kind| catalog::component(&kind)?.prop(key))
            .map(|prop| prop.group.title());
        if let Some(group) = group {
            self.folded.update(|f| {
                f.remove(group);
            });
        }
    }
}

/// The problems of the project.
pub fn problems(cx: &BuildCtx) -> View {
    let studio: Studio = cx.expect_env();
    let found = studio.found.get();
    let rows = found.iter().enumerate().map(|(i, problem)| {
        let (go, own) = (studio.clone(), problem.clone());
        let tint = match problem.severity {
            Severity::Error => ColorToken::Destructive,
            Severity::Warning => ColorToken::Warning,
        };
        let kind = match problem.severity {
            Severity::Error => "Error",
            Severity::Warning => "Warning",
        };
        let inside = row([
            small_icon(IconName::Warning).color(tint).label(kind).into(),
            wide(150.0, faint(studio.place_name(&problem.place))),
            View::from(expanded(
                text(format!("{} {}", problem.message, problem.fix))
                    .size(13.0)
                    .text_color(ColorToken::Label),
            )),
        ])
        .spacing(8.0)
        .cross(CrossAlign::Center)
        .padding(edges(3.0, 8.0, 3.0, 8.0));
        View::from(
            pad(
                edges(0.0, 4.0, 0.0, 4.0),
                area(
                    &problem.message,
                    constrained(
                        BoxConstraints::new(0.0, f32::INFINITY, ROW, f32::INFINITY),
                        inside,
                    ),
                )
                .value(&problem.fix)
                .on_press(move |_| go.show_problem(&own)),
            )
            .key(i),
        )
    });
    let rows: Vec<View> = if found.is_empty() {
        vec![nothing(
            "Everything is fine",
            "Mistakes in the project, such as a button that goes to a page that is not there, \
             are listed here.",
        )]
    } else {
        rows.collect()
    };
    scroll_view(pad(edges(0.0, 0.0, 8.0, 0.0), stretched(rows)))
        .focusable(false)
        .into()
}
