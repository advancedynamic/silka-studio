//! The pictures of the components and of the tools, drawn on a 16 point grid.

use silka::prelude::IconName;
use silka::widgets::{icon, icon_path, Icon};

/// A filled box.
fn block(x: f32, y: f32, w: f32, h: f32) -> String {
    format!("M{x} {y}h{w}v{h}h-{w}z")
}

/// An empty box with a line of `t` around it; the inside goes the other way
/// round, which leaves it open.
fn frame(x: f32, y: f32, w: f32, h: f32, t: f32) -> String {
    let (iw, ih) = (w - 2.0 * t, h - 2.0 * t);
    format!("{}M{} {}v{ih}h{iw}v-{ih}z", block(x, y, w, h), x + t, y + t)
}

/// A circle, or a ring when `t` is given.
fn disc(x: f32, y: f32, r: f32, t: Option<f32>) -> String {
    // The usual distance for four curves that look like a circle.
    let k = 0.5523;
    let ring = |r: f32, back: bool| {
        let c = r * k;
        let s = if back { -1.0 } else { 1.0 };
        format!(
            "M{} {y}C{} {} {} {} {x} {}C{} {} {} {} {} {y}C{} {} {} {} {x} {}C{} {} {} {} {} {y}z",
            x - r,
            x - r,
            y - s * c,
            x - c,
            y - s * r,
            y - s * r,
            x + c,
            y - s * r,
            x + r,
            y - s * c,
            x + r,
            x + r,
            y + s * c,
            x + c,
            y + s * r,
            y + s * r,
            x - c,
            y + s * r,
            x - r,
            y + s * c,
            x - r,
        )
    };
    let mut path = ring(r, false);
    if let Some(t) = t {
        path.push_str(&ring(r - t, true));
    }
    path
}

const L: f32 = 1.25;

fn kind_path(kind: &str) -> Option<String> {
    let outer = || frame(1.5, 2.5, 13.0, 11.0, L);
    let field = || frame(1.0, 4.5, 14.0, 7.0, L);
    Some(match kind {
        "page" => frame(3.0, 1.5, 10.0, 13.0, L),
        "row" => {
            frame(1.0, 4.0, 4.0, 8.0, L)
                + &frame(6.0, 4.0, 4.0, 8.0, L)
                + &frame(11.0, 4.0, 4.0, 8.0, L)
        }
        "column" => {
            frame(3.0, 1.0, 10.0, 4.0, L)
                + &frame(3.0, 6.0, 10.0, 4.0, L)
                + &frame(3.0, 11.0, 10.0, 4.0, L)
        }
        "grid" => {
            frame(1.5, 1.5, 6.0, 6.0, L)
                + &frame(8.5, 1.5, 6.0, 6.0, L)
                + &frame(1.5, 8.5, 6.0, 6.0, L)
                + &frame(8.5, 8.5, 6.0, 6.0, L)
        }
        "card" => outer() + &block(4.0, 5.0, 5.0, 1.25) + &block(4.0, 8.0, 8.0, 1.25),
        "split" => outer() + &block(5.5, 2.5, L, 11.0),
        "tabs" | "tab" => {
            frame(1.5, 5.0, 13.0, 9.0, L) + &block(1.5, 2.0, 5.0, 3.0) + &block(7.5, 2.0, 4.0, 1.25)
        }
        "scroll" => outer() + &block(11.0, 5.0, 1.5, 4.0),
        "divider" => block(1.5, 7.4, 13.0, L),
        "spacer" => {
            block(1.5, 3.0, L, 10.0) + &block(13.25, 3.0, L, 10.0) + &block(4.0, 7.4, 8.0, L)
        }
        "heading" => {
            block(3.0, 2.5, 2.0, 11.0) + &block(11.0, 2.5, 2.0, 11.0) + &block(5.0, 7.0, 6.0, 2.0)
        }
        "text" => {
            block(2.0, 3.0, 12.0, 1.5) + &block(2.0, 6.5, 12.0, 1.5) + &block(2.0, 10.0, 7.0, 1.5)
        }
        "badge" => field() + &block(4.0, 7.4, 8.0, L),
        "link" => frame(1.0, 5.0, 8.5, 6.0, L) + &frame(6.5, 5.0, 8.5, 6.0, L),
        "button" => block(1.0, 4.5, 14.0, 7.0),
        "icon_button" => {
            frame(2.0, 2.0, 12.0, 12.0, L) + &block(7.4, 5.0, L, 6.0) + &block(5.0, 7.4, 6.0, L)
        }
        "text_field" => field() + &block(3.5, 6.25, L, 3.5),
        "text_area" => {
            outer()
                + &block(4.0, 5.0, 8.0, L)
                + &block(4.0, 7.5, 8.0, L)
                + &block(4.0, 10.0, 4.0, L)
        }
        "number_field" => field() + "M10.5 7.2l1.5-1.7l1.5 1.7zM10.5 8.8l1.5 1.7l1.5-1.7z",
        "checkbox" => frame(2.5, 2.5, 11.0, 11.0, L) + "M5 8.2l1-1l1.5 1.5l3.3-3.4l1 1l-4.3 4.4z",
        "switch" => frame(1.0, 4.5, 14.0, 7.0, L) + &block(9.5, 6.5, 3.5, 3.0),
        "radio" => disc(8.0, 8.0, 6.0, Some(L)) + &disc(8.0, 8.0, 2.75, None),
        "select" | "menu_button" => field() + "M9.5 7l1.9 2.2l1.9-2.2z",
        "combo_box" => field() + "M9.5 7l1.9 2.2l1.9-2.2z" + &block(3.5, 6.25, L, 3.5),
        "slider" => block(1.0, 7.4, 14.0, L) + &disc(6.0, 8.0, 3.0, None),
        "date_picker" => {
            outer()
                + &block(1.5, 5.0, 13.0, L)
                + &block(4.0, 1.0, L, 2.0)
                + &block(10.75, 1.0, L, 2.0)
        }
        "file_picker" => "M3 1.5h6.5l3.5 3.5v9.5h-10zM4.25 2.75v10.5h7.5v-7.5h-3v-3z".to_string(),
        "table" => {
            outer()
                + &block(1.5, 5.75, 13.0, L)
                + &block(1.5, 9.5, 13.0, 1.0)
                + &block(6.0, 2.5, 1.0, 11.0)
        }
        "list" => [3.5, 7.4, 11.3]
            .map(|y| block(1.5, y, 1.5, 1.5) + &block(5.0, y, 9.5, L))
            .concat(),
        "line_chart" => {
            block(1.5, 2.0, L, 12.0)
                + &block(1.5, 12.75, 13.0, L)
                + "M4 10.5l3-4l2.5 2l3.5-5l1 .7l-4.2 6.2l-2.5-2l-2.3 3z"
        }
        "bar_chart" => {
            block(1.5, 2.0, L, 12.0)
                + &block(1.5, 12.75, 13.0, L)
                + &block(4.25, 8.0, 2.0, 4.0)
                + &block(7.5, 4.0, 2.0, 8.0)
                + &block(10.75, 6.0, 2.0, 6.0)
        }
        "pie_chart" => {
            disc(8.0, 8.0, 6.5, Some(L)) + &block(7.4, 2.0, L, 6.5) + &block(7.4, 7.4, 6.5, L)
        }
        "gauge" => disc(8.0, 8.0, 6.5, Some(L)) + "M7.3 8l3-4l1 .7l-2.6 4.3z",
        "stat" => block(2.0, 3.0, 5.0, L) + &block(2.0, 6.5, 12.0, 4.0) + &block(2.0, 12.5, 8.0, L),
        "progress" => frame(1.0, 6.0, 14.0, 4.0, 1.0) + &block(2.0, 7.0, 7.0, 2.0),
        "spinner" => disc(8.0, 8.0, 6.0, Some(L)),
        "alert" => outer() + &block(7.4, 5.0, L, 3.5) + &block(7.4, 9.75, L, L),
        "dialog" => outer() + &block(1.5, 2.5, 13.0, 2.75),
        "breadcrumb" => {
            block(1.0, 7.0, 3.0, 2.0)
                + "M5.5 5.5l1-.8l2.5 3.3l-2.5 3.3l-1-.8l2-2.5z"
                + &block(10.5, 7.0, 4.5, 2.0)
        }
        "pagination" => [1.0, 6.0, 11.0]
            .map(|x| frame(x, 6.0, 4.0, 4.0, 1.0))
            .concat(),
        "image" => outer() + "M3 12l3.5-4.5l2.5 3l1.5-1.7l2.7 3.2z" + &disc(11.0, 5.8, 1.1, None),
        _ => return None,
    })
}

/// The picture of a component.
pub fn kind_icon(kind: &str) -> Icon {
    match kind_path(kind) {
        Some(path) => icon_path(format!("studio.kind.{kind}"), path, 16.0),
        None => {
            let name = studio_model::catalog::component(kind).map_or("star", |spec| spec.icon);
            icon(named(name).unwrap_or(IconName::Star))
        }
    }
    .size_raw(16.0)
    .decorative()
}

/// One of [`studio_model::style::ICONS`].
pub fn named(name: &str) -> Option<IconName> {
    IconName::ALL
        .into_iter()
        .zip(studio_model::style::ICONS)
        .find_map(|(icon, key)| (*key == name).then_some(icon))
}

/// The pictures on the toolbar and in the panels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Left,
    Right,
    Bottom,
    Undo,
    Redo,
    Save,
    Folder,
    Settings,
    Hidden,
    Formula,
}

pub fn tool_icon(tool: Tool) -> Icon {
    let outer = || frame(1.5, 2.5, 13.0, 11.0, L);
    let path = match tool {
        Tool::Left => outer() + &block(2.75, 3.75, 3.25, 8.5),
        Tool::Right => outer() + &block(10.0, 3.75, 3.25, 8.5),
        Tool::Bottom => outer() + &block(2.75, 9.5, 10.5, 2.75),
        Tool::Undo => "M6 2l1 1l-2.2 2.3h4.7c2.6 0 4.5 1.9 4.5 4.3s-1.900 4.400-4.500 4.400h-3.500v-1.400h3.500c1.800 0 3.100-1.300 3.100-3s-1.300-2.900-3.100-2.900h-4.700l2.200 2.300l-1 1l-4-4z".to_string(),
        Tool::Redo => "M10 2l-1 1l2.2 2.3h-4.7c-2.600 0-4.500 1.900-4.500 4.300s1.900 4.400 4.500 4.400h3.500v-1.400h-3.500c-1.800 0-3.100-1.300-3.100-3s1.300-2.900 3.100-2.900h4.700l-2.200 2.300l1 1l4-4z".to_string(),
        Tool::Save => outer() + &block(4.5, 3.0, 7.0, 3.5) + &block(4.5, 9.0, 7.0, 4.0),
        Tool::Folder => {
            "M1.500 3h5l1.500 1.750h6.500v8.750h-13zM2.750 4.250v8h10.500v-6.250h-5.800l-1.500-1.750z".to_string()
        }
        Tool::Settings => {
            [3.5, 7.4, 11.3].map(|y| block(1.5, y, 13.0, L)).concat()
                + &block(9.5, 2.4, 2.2, 3.5)
                + &block(4.0, 6.3, 2.2, 3.5)
                + &block(8.0, 10.2, 2.2, 3.5)
        }
        Tool::Hidden => {
            "M1 8c3.500-5.300 10.500-5.300 14 0c-3.500 5.300-10.500 5.300-14 0zM2.700 8c3 3.700 7.600 3.700 10.600 0c-3-3.700-7.600-3.700-10.600 0z".to_string()
                + &disc(8.0, 8.0, 1.8, None)
                + "M3.200 2.200l1-.800l8.600 12.400l-1 .800z"
        }
        Tool::Formula => {
            "M3.300 13.500v-5.300h-1.600v-1.300h1.600v-1.600c0-1.900 1-2.800 2.600-2.800c.500 0 .900 .100 1.200 .200v1.300c-.300-.100-.600-.200-1-.200c-1 0-1.400 .500-1.400 1.600v1.500h2v1.300h-2v5.300z".to_string() + "M8.500 7l1-.800l4.800 5.800l-1 .800zM13.300 6.200l1 .800l-4.800 5.800l-1-.800z"
        }
    };
    icon_path(format!("studio.tool.{tool:?}"), path, 16.0)
        .size_raw(16.0)
        .decorative()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_component_and_every_named_icon_has_a_picture() {
        for spec in studio_model::catalog::catalog() {
            assert!(
                kind_path(spec.kind).is_some() || named(spec.icon).is_some(),
                "{}",
                spec.kind
            );
        }
        for name in studio_model::style::ICONS {
            assert_eq!(
                named(name).unwrap().name().replace('_', "."),
                name.replace('_', ".")
            );
        }
    }
}
