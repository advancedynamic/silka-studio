//! A page as nested boxes with the names of its components: for the pictures of
//! the templates, where nothing has to be loaded or run.

use silka::core::view::tagged;
use silka::paint::Insets;
use silka::prelude::*;
use studio_model::catalog;
use studio_model::document::{Node, Page, Project, Size};

use crate::icons::kind_icon;
use crate::kit::*;
use crate::layers::node_text;
use crate::studio::node_title;

/// A page as boxes.
pub fn page_sketch(page: &Page) -> View {
    let t = active_theme();
    box_of(&t, &page.root, true)
}

fn box_of(t: &Theme, node: &Node, is_page: bool) -> View {
    let spec = catalog::component(&node.kind);
    let holds = spec.is_some_and(|s| s.is_container());
    let across = matches!(node.kind.as_str(), "row" | "split" | "grid" | "tabs");
    let view: View = if holds {
        let children = node.children.iter().map(|child| {
            let view = box_of(t, child, false);
            // The width a component has on its own is up to its own layout.
            if across && child.layout.width == Size::Fill {
                expanded(view).into()
            } else {
                view
            }
        });
        let mut inside: Vec<View> = children.collect();
        if inside.is_empty() && !is_page {
            inside.push(faint("Nothing in it yet").into());
        }
        let content = if across {
            row(inside).cross(CrossAlign::Start)
        } else {
            column(inside).cross(CrossAlign::Stretch)
        };
        let content = content.spacing((node.layout.gap as f32 * 4.0).max(6.0));
        if is_page {
            content.padding(Insets::all(20.0)).into()
        } else {
            column([
                View::from(small(node_title(node)).text_color_raw(pale_ink(&active_theme()))),
                content.into(),
            ])
            .spacing(6.0)
            .cross(CrossAlign::Stretch)
            .padding(edges(6.0, 10.0, 10.0, 10.0))
            .border(1.0, t.color.separator)
            .corners(t.corners(6.0))
            .into()
        }
    } else {
        let words = node_text(node);
        let title = spec.map_or(node.kind.as_str(), |s| s.title);
        row([
            kind_icon(&node.kind)
                .color_raw(soft_ink(&active_theme()))
                .into(),
            View::from(body(if words.is_empty() { title } else { &words })),
        ])
        .spacing(8.0)
        .cross(CrossAlign::Center)
        .padding(Insets::symmetric(10.0, 7.0))
        .background(t.color.surface_hover)
        .corners(t.corners(5.0))
        .into()
    };
    let (w, h) = (
        fixed_size(node.layout.width),
        fixed_size(node.layout.height),
    );
    let limits = BoxConstraints::new(
        w.unwrap_or(0.0),
        w.unwrap_or(f32::INFINITY),
        h.unwrap_or(0.0),
        h.unwrap_or(f32::INFINITY),
    );
    let view = if is_page {
        view
    } else {
        constrained(limits, view).into()
    };
    tagged(&node.id, view)
}

fn fixed_size(size: Size) -> Option<f32> {
    match size {
        Size::Fixed(points) => Some(points as f32),
        _ => None,
    }
}

/// The page in small, for the templates.
pub fn miniature(project: &Project, width: f32, height: f32) -> View {
    let t = active_theme();
    let Some(page) = project.page(&project.start_page) else {
        return gap(width, height);
    };
    let zoom = width / 760.0;
    let page = design_surface(page_sketch(page))
        .active(false)
        .zoom(zoom)
        .content_constraints(BoxConstraints::new(
            760.0,
            760.0,
            height / zoom,
            f32::INFINITY,
        ));
    sized(
        width,
        height,
        stack([crate::area::picture(page)])
            .expand()
            .background(t.color.background),
    )
}
