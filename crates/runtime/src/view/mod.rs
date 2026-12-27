//! Draws the components of the catalog.
//!
//! Every node is a silka component of its own, named after its id. It reads
//! the values it shows while it is built, so only that component is built again
//! when one of them changes.

mod charts;
pub(crate) mod data;
mod inputs;
mod look;
mod navigation;
pub(crate) mod overlays;

use std::rc::Rc;

use silka::core::app::BuildCtx;
use silka::core::signals::{untracked, use_signal, Signal};
use silka::core::tree::Axis;
use silka::core::view::{fixed, item, pad};
use silka::paint::Size as Points;
use silka::prelude::*;
use studio_model::{Align, Justify, Layout, NodeId, Page, Size, Value};

use crate::frame::{columns, framed, Cell, Shape};
use crate::parts::Part;
use crate::session::{put, Place, Session};
use look::{color, font, insets, label_text, radius};

/// One page: on the canvas of the Studio, or inside [`app_view`](crate::app_view).
///
/// It is as wide as its room and as tall as its content, and at least as tall
/// as the smallest height it is given.
pub fn page_view(cx: &BuildCtx, session: &Session, page: &Page) -> View {
    session.attach(cx);
    if session.is_design() {
        let sheet = session.sheet(page);
        let place = Place::of(sheet.clone());
        let content = node(session, &sheet.root, &place, Align::Stretch);
        return overlays::on_canvas(session, &place, content);
    }
    let (s, page) = (session.clone(), page.clone());
    overlays::layers(session, move || page_body(&s, &page))
}

/// A page that scrolls when its window is too low for it.
pub(crate) fn page_body(session: &Session, page: &Page) -> View {
    let sheet = session.sheet(page);
    let (session, place) = (session.clone(), Place::of(sheet));
    component(format!("page {}", page.id), move |_| {
        scroll_view(node(&session, &place.sheet.root, &place, Align::Stretch))
            .fill_viewport()
            .into()
    })
}

/// One node with everything in it. `align` is where the parent puts things
/// that are narrower than their room.
pub(crate) fn node(session: &Session, part: &Rc<Part>, place: &Place, align: Align) -> View {
    let (session, part, place) = (session.clone(), part.clone(), place.clone());
    // The kind is in the name because every kind remembers other things.
    component(format!("{} {}", part.kind, part.id), move |_| {
        let label = if part.name.is_empty() {
            &part.kind
        } else {
            &part.name
        };
        // One component that fails must not take the window with it.
        let drawn = silka::core::recover::guard_view_or(
            label,
            || draw(&session, &part, &place),
            |_| look::notice_box(&format!("“{label}” cannot be shown.")),
        );
        // The name for the canvas is inside the frame, so that the outline
        // follows the component and not the room around it.
        framed(
            shape(&session, &part, align),
            design_node(part.id.as_str(), drawn),
            Vec::new(),
        )
    })
}

/// The height of things without one of their own, in a page that is as tall as
/// its content.
fn open_height(kind: &str) -> Option<f32> {
    Some(match kind {
        "table" => 300.0,
        "list" | "line_chart" | "bar_chart" | "pie_chart" => 260.0,
        "scroll" => 240.0,
        "split" => 320.0,
        _ => return None,
    })
}

/// The width of an input that should be as wide as its content, which has
/// nothing to do with how wide the text in it will be.
fn own_width(kind: &str) -> Option<f32> {
    Some(match kind {
        "text_field" | "combo_box" | "slider" => 240.0,
        "text_area" | "file_picker" => 320.0,
        "select" => 200.0,
        "date_picker" | "number_field" => 160.0,
        "line_chart" | "bar_chart" | "pie_chart" | "table" | "list" | "split" => 420.0,
        "gauge" | "progress" => 200.0,
        _ => return None,
    })
}

fn shape(session: &Session, part: &Part, align: Align) -> Shape {
    let layout = &part.layout;
    let mut shape = Shape::new(layout.width, layout.height);
    if layout.width == Size::Hug {
        shape.width = own_width(&part.kind);
    }
    shape.max_width = layout.max_width.map(|width| width.max(0.0) as f32);
    shape.open_height = open_height(&part.kind);
    shape.align = align;
    if session.is_design() && is_empty_container(part) {
        // Something has to be there to drop a component into.
        shape.min = Points::new(80.0, 48.0);
    }
    shape
}

fn is_empty_container(part: &Part) -> bool {
    part.children.is_empty() && part.spec.is_some_and(|spec| spec.is_container())
}

fn draw(session: &Session, part: &Rc<Part>, place: &Place) -> View {
    let inner = match part.kind.as_str() {
        // These use the padding and the color themselves.
        "card" => return card_view(session, part, place),
        "scroll" => return scroll(session, part, place),
        "page" | "column" | "tab" => stacked(session, part, place, Axis::Vertical, false),
        "row" => {
            let wrap = truthy(session, part, place, "wrap");
            stacked(session, part, place, Axis::Horizontal, wrap)
        }
        "grid" => grid_view(session, part, place),
        "split" => split(session, part, place),
        "tabs" => navigation::tabs_view(session, part, place),
        "divider" => {
            let line = divider();
            if text_of(session, part, place, "direction") == "vertical" {
                line.vertical().into()
            } else {
                line.into()
            }
        }
        "spacer" => fixed(0.0, 0.0).into(),
        "heading" | "text" => words(session, part, place),
        "badge" => look::badge_of(
            &text_of(session, part, place, "text"),
            &text_of(session, part, place, "tone"),
            &text_of(session, part, place, "variant"),
        ),
        "link" => navigation::link(session, part, place),
        "button" | "icon_button" => inputs::button_view(session, part, place),
        "table" => data::table_view(session, part, place),
        "list" => data::list_view(session, part, place),
        "line_chart" | "bar_chart" | "pie_chart" => charts::chart(session, part, place),
        "gauge" => charts::gauge(session, part, place),
        "stat" => charts::stat_view(session, part, place),
        "progress" | "spinner" | "alert" => look::feedback(session, part, place),
        "menu_button" => navigation::menu_view(session, part, place),
        "breadcrumb" => navigation::breadcrumb_view(session, part, place),
        "pagination" => navigation::pagination_view(session, part, place),
        "image" => look::image_view(session, part, place),
        "icon" => look::icon_view(session, part, place),
        _ if part.is_input() => inputs::input(session, part, place),
        other => look::notice_box(&format!("This version cannot show “{other}”.")),
    };
    dressed(&part.layout, inner)
}

/// Adds the padding, the color and the corners of a layout.
fn dressed(layout: &Layout, inner: View) -> View {
    let padding = insets(layout);
    if padding == silka::paint::Insets::ZERO
        && layout.background.is_none()
        && layout.radius.is_none()
    {
        return inner;
    }
    let mut dressed = pad(padding, inner);
    if let Some(background) = layout.background.as_deref().and_then(color) {
        dressed = dressed.background(background);
    }
    if let Some(corners) = layout.radius.as_deref().and_then(radius) {
        dressed = dressed.corners(corners);
    }
    dressed.into()
}

// -- values -----------------------------------------------------------------

pub(crate) fn text_of(session: &Session, part: &Part, place: &Place, key: &str) -> String {
    session.prop(part, place, key).to_text()
}

pub(crate) fn truthy(session: &Session, part: &Part, place: &Place, key: &str) -> bool {
    studio_model::formula::truthy(&session.prop(part, place, key))
}

fn number_of(session: &Session, part: &Part, place: &Place, key: &str) -> Option<f64> {
    match session.prop(part, place, key) {
        Value::Number(number) => Some(number),
        Value::Text(text) => text.trim().parse().ok().filter(|n: &f64| n.is_finite()),
        _ => None,
    }
}

/// A list of texts; one text with commas is a list, too.
fn texts_of(session: &Session, part: &Part, place: &Place, key: &str) -> Vec<String> {
    match session.prop(part, place, key) {
        Value::List(items) => items.iter().map(Value::to_text).collect(),
        Value::Empty => Vec::new(),
        other => other
            .to_text()
            .split(',')
            .map(|text| text.trim().to_string())
            .filter(|text| !text.is_empty())
            .collect(),
    }
}

/// What is shown for the texts of [`texts_of`]: the values stay the same in
/// every language, because formulas and services know them.
fn shown_texts(session: &Session, texts: &[String]) -> Vec<String> {
    let loaded = session.project();
    texts
        .iter()
        .map(|text| loaded.project.shown(text).to_string())
        .collect()
}

/// Whether a component and everything around it is switched on.
fn is_enabled(session: &Session, part: &Part, place: &Place) -> bool {
    part.enabled_by
        .iter()
        .all(|(lists, prop)| session.holds(prop, &place.inside(*lists), false))
}

// -- containers -------------------------------------------------------------

/// The children that are visible now, and components that draw nothing and
/// follow the conditions. That way a condition is worked out as often as its
/// values change, but the container is built again only when the answer does.
///
/// A hook: called once by every container.
fn visible_children(
    session: &Session,
    part: &Rc<Part>,
    place: &Place,
) -> (Vec<Rc<Part>>, Vec<View>) {
    let holds = {
        let session = session.clone();
        move |child: &Part, place: &Place| {
            child
                .visible
                .as_ref()
                .is_none_or(|prop| session.holds(prop, place, false))
        }
    };
    let hidden: Signal<Vec<NodeId>> = use_signal(|| {
        untracked(|| {
            part.children
                .iter()
                .filter(|child| !holds(child, place))
                .map(|child| child.id.clone())
                .collect()
        })
    });
    let children = part.children.iter().filter(|child| child.kind != "dialog");
    if session.is_design() {
        return (children.cloned().collect(), Vec::new());
    }
    let mut watchers = Vec::new();
    for child in part.children.iter().filter(|child| child.visible.is_some()) {
        let (child, place, holds) = (child.clone(), place.clone(), holds.clone());
        watchers.push(component(format!("shown {}", child.id), move |_| {
            let visible = holds(&child, &place);
            let mut now = hidden.peek();
            now.retain(|id| *id != child.id);
            if !visible {
                now.push(child.id.clone());
            }
            now.sort();
            let mut old = hidden.peek();
            old.sort();
            if now != old {
                hidden.set(now);
            }
            fixed(0.0, 0.0).into()
        }));
    }
    let shown = children
        .filter(|child| hidden.with(|hidden| !hidden.contains(&child.id)))
        .cloned()
        .collect();
    (shown, watchers)
}

fn with_watchers(view: View, watchers: Vec<View>) -> View {
    if watchers.is_empty() {
        view
    } else {
        framed(Shape::new(Size::Hug, Size::Hug), view, watchers)
    }
}

/// The inside of a page, a row, a column, a tab or a dialog.
fn stacked(session: &Session, part: &Rc<Part>, place: &Place, axis: Axis, wrap: bool) -> View {
    let (children, watchers) = visible_children(session, part, place);
    if session.is_design() && children.is_empty() {
        return look::drop_here(part);
    }
    let views = children
        .iter()
        .map(|child| {
            let view = node(session, child, place, part.layout.align);
            in_line(child, axis, wrap, view)
        })
        .collect();
    with_watchers(line_up(&part.layout, axis, wrap, views), watchers)
}

fn line_up(layout: &Layout, axis: Axis, wrap: bool, children: Vec<View>) -> View {
    let gap = active_theme().space(layout.gap.max(0.0) as f32);
    let line = match axis {
        Axis::Horizontal => row(children),
        Axis::Vertical => column(children),
    };
    let line = if wrap { line.wrap() } else { line };
    line.gap(gap, gap)
        .cross(match layout.align {
            Align::Start => CrossAlign::Start,
            Align::Center => CrossAlign::Center,
            Align::End => CrossAlign::End,
            Align::Stretch => CrossAlign::Stretch,
        })
        .main(match layout.justify {
            Justify::Start => MainAlign::Start,
            Justify::Center => MainAlign::Center,
            Justify::End => MainAlign::End,
            Justify::SpaceBetween => MainAlign::SpaceBetween,
            Justify::SpaceAround => MainAlign::SpaceAround,
            Justify::SpaceEvenly => MainAlign::SpaceEvenly,
        })
        .into()
}

/// Controls that keep their size when there is no room; everything else gets
/// narrower.
fn is_rigid(kind: &str) -> bool {
    matches!(
        kind,
        "button"
            | "icon_button"
            | "menu_button"
            | "badge"
            | "icon"
            | "image"
            | "spinner"
            | "divider"
    )
}

/// A child of a row or a column with the share of the room it asks for.
fn in_line(child: &Part, axis: Axis, wrap: bool, view: View) -> View {
    let layout = &child.layout;
    let (main, cross) = match axis {
        Axis::Horizontal => (layout.width, layout.height),
        Axis::Vertical => (layout.height, layout.width),
    };
    let mut line = item(view);
    if main == Size::Fill || child.kind == "spacer" {
        line = line.grow(1.0);
        // In a column the content still counts: a page that scrolls has room
        // for all of it.
        if axis == Axis::Horizontal && !wrap {
            line = line.basis(0.0);
        }
    }
    if axis == Axis::Horizontal && !is_rigid(&child.kind) {
        line = line.shrink(1.0);
    }
    if cross == Size::Fill || child.kind == "divider" {
        line = line.align_self(CrossAlign::Stretch);
    }
    line.into()
}

fn grid_view(session: &Session, part: &Rc<Part>, place: &Place) -> View {
    let (children, watchers) = visible_children(session, part, place);
    if session.is_design() && children.is_empty() {
        return look::drop_here(part);
    }
    let count = number_of(session, part, place, "columns").unwrap_or(2.0);
    let narrowest = number_of(session, part, place, "min_column_width").unwrap_or(0.0);
    let cells = children
        .iter()
        .map(|child| Cell {
            fills_width: child.layout.width == Size::Fill,
            // Tiles of one line look best when they end at the same height.
            fills_height: child.layout.height == Size::Fill
                || matches!(child.kind.as_str(), "stat" | "card"),
            align: part.layout.align,
        })
        .collect();
    let views = children
        .iter()
        .map(|child| node(session, child, place, part.layout.align))
        .collect();
    let gap = active_theme().space(part.layout.gap.max(0.0) as f32);
    let grid = columns(
        count.clamp(1.0, 48.0) as usize,
        narrowest.max(0.0) as f32,
        gap,
        cells,
        views,
    );
    with_watchers(grid, watchers)
}

fn card_view(session: &Session, part: &Rc<Part>, place: &Place) -> View {
    let t = active_theme();
    let title = text_of(session, part, place, "title");
    let subtitle = text_of(session, part, place, "subtitle");
    let content = stacked(session, part, place, Axis::Vertical, false);
    let mut parts: Vec<View> = Vec::new();
    let mut head: Vec<View> = Vec::new();
    if !title.is_empty() {
        let title = text(title.clone())
            .font(FontToken::Headline)
            .text_color(ColorToken::Label);
        head.push(title.into());
    }
    if !subtitle.is_empty() {
        head.push(label_text(
            &subtitle,
            FontToken::Subheadline,
            ColorToken::SecondaryLabel,
        ));
    }
    if !head.is_empty() {
        parts.push(column(head).spacing(t.space(0.5)).into());
    }
    if !part.children.is_empty() || session.is_design() {
        parts.push(item(content).grow(1.0).into());
    }
    let inside = column(parts)
        .cross(CrossAlign::Stretch)
        .spacing(t.space(part.layout.gap.max(0.0) as f32));
    let mut card = card([inside]).padding_raw(insets(&part.layout));
    let mut style = card.style();
    if let Some(background) = part.layout.background.as_deref().and_then(color) {
        style.surface.background = background;
    }
    if let Some(corners) = part.layout.radius.as_deref().and_then(radius) {
        style.surface.corners = corners;
    }
    card = card.style_with(silka::widgets::card::CardStyle {
        padding: insets(&part.layout),
        ..style
    });
    if !title.is_empty() {
        card = card.label(title);
    }
    if part.events.contains_key("click") {
        let (session, part, place) = (session.clone(), part.clone(), place.clone());
        card = card
            .disabled(!is_enabled(&session, &part, &place))
            .on_press(move || session.fire(&part, &place, "click", None));
    }
    card.into()
}

fn scroll(session: &Session, part: &Rc<Part>, place: &Place) -> View {
    let direction = text_of(session, part, place, "direction");
    let axis = if direction == "horizontal" {
        Axis::Horizontal
    } else {
        Axis::Vertical
    };
    let inside = stacked(session, part, place, axis, false);
    let plain = Layout {
        padding: part.layout.padding,
        ..Layout::default()
    };
    let inside = dressed(&plain, inside);
    let view: View = match direction.as_str() {
        "horizontal" => scroll_view(inside).horizontal().fill_viewport().into(),
        "both" => scroll_view(scroll_view(inside).horizontal())
            .fill_viewport()
            .into(),
        _ => scroll_view(inside).fill_viewport().into(),
    };
    let around = Layout {
        padding: Default::default(),
        ..part.layout.clone()
    };
    dressed(&around, view)
}

fn split(session: &Session, part: &Rc<Part>, place: &Place) -> View {
    let start = number_of(session, part, place, "fraction").unwrap_or(0.3);
    let start = start.clamp(0.05, 0.95) as f32;
    // Where the line was dragged to, and which start value that was for.
    let dragged = use_signal(|| (start, start));
    if dragged.peek().0 != start {
        dragged.set((start, start));
    }
    let (children, watchers) = visible_children(session, part, place);
    let pane = |index: usize| -> View {
        let Some(child) = children.get(index) else {
            return if session.is_design() {
                look::drop_here(part)
            } else {
                fixed(0.0, 0.0).into()
            };
        };
        // A part of a split view always fills its side.
        let line = item(node(session, child, place, part.layout.align));
        let line = match child.layout.height {
            Size::Fixed(_) => line,
            _ => line.grow(1.0).basis(0.0).shrink(1.0),
        };
        column([line]).cross(CrossAlign::Stretch).into()
    };
    let direction = text_of(session, part, place, "direction");
    let view = split_view(pane(0), pane(1)).fraction(dragged.get().1);
    let view = if direction == "vertical" {
        view.vertical()
    } else {
        view.horizontal()
    };
    let view = view.on_resize(move |fraction| put(dragged, (start, fraction)));
    with_watchers(view.into(), watchers)
}

// -- texts ------------------------------------------------------------------

fn words(session: &Session, part: &Rc<Part>, place: &Place) -> View {
    let is_heading = part.kind == "heading";
    let content = text_of(session, part, place, "text");
    let size = text_of(
        session,
        part,
        place,
        if is_heading { "level" } else { "size" },
    );
    let ink = text_of(session, part, place, "color");
    let mut words = text(content).font(font(&size));
    words = match color(&ink) {
        Some(ink) => words.text_color_raw(ink),
        None => words.text_color(ColorToken::Label),
    };
    if !is_heading {
        words = match text_of(session, part, place, "weight").as_str() {
            "medium" => words.font_medium(),
            "semibold" => words.font_semibold(),
            "bold" => words.font_bold(),
            _ => words,
        };
        let lines = number_of(session, part, place, "max_lines").unwrap_or(0.0);
        if lines >= 1.0 {
            words = words.max_lines(lines as usize);
        }
    }
    let main = match text_of(session, part, place, "text_align").as_str() {
        "center" => MainAlign::Center,
        "end" => MainAlign::End,
        _ => return words.into(),
    };
    row([item(words).shrink(1.0)]).main(main).into()
}
