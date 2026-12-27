//! The small controls all panels are made of, so that every row, field and
//! button in the window has the same height, text and spacing.

use silka::core::view::{fixed, flexible, pad};
use silka::core::MainAlign;
use silka::paint::{Color, Insets, Size};
use silka::prelude::*;
use silka::widgets::menu::MenuEntry;
use silka::widgets::Icon;

use crate::area::{area, Area, Press};
use crate::icons::{tool_icon, Tool};
use crate::studio::Studio;

/// The height of a field or a button in a panel.
pub const FIELD: f32 = 24.0;
/// The height of a row in a list.
pub const ROW: f32 = 24.0;
/// The space at the left and right edge of a panel.
pub const EDGE: f32 = 12.0;
/// The width of the names in front of the fields of the inspector.
const NAMES: f32 = 92.0;

/// The surface of the panels, one step apart from the canvas.
pub fn panel_color(t: &Theme) -> Color {
    match t.appearance {
        Appearance::Light => Color::hex(0xF7F7F8),
        Appearance::Dark => Color::hex(0x28282A),
    }
}

/// What lies behind the page.
pub fn desk_color(t: &Theme) -> Color {
    match t.appearance {
        Appearance::Light => Color::hex(0xE8E8EB),
        Appearance::Dark => Color::hex(0x1B1B1D),
    }
}

pub fn line_color(t: &Theme) -> Color {
    match t.appearance {
        Appearance::Light => Color::hex(0xDCDCDF),
        Appearance::Dark => Color::hex(0x414145),
    }
}

/// The colour of a selected row, with the text still readable on it.
pub fn chosen_color(t: &Theme) -> Color {
    match t.appearance {
        Appearance::Light => t.color.accent.with_alpha(0.16),
        Appearance::Dark => t.color.accent.with_alpha(0.32),
    }
}

/// Text and pictures that support something else. A little stronger than the
/// theme has it, because nearly all of this window is small text.
pub fn soft_ink(t: &Theme) -> Color {
    match t.appearance {
        Appearance::Light => Color::hex(0x5C5C62),
        Appearance::Dark => Color::hex(0xB4B4BA),
    }
}

pub fn pale_ink(t: &Theme) -> Color {
    match t.appearance {
        Appearance::Light => Color::hex(0x8A8A90),
        Appearance::Dark => Color::hex(0x828288),
    }
}

pub fn body(words: impl Into<String>) -> silka::widgets::Text {
    text(words)
        .size(13.0)
        .text_color(ColorToken::Label)
        .single_line()
}

pub fn faint(words: impl Into<String>) -> silka::widgets::Text {
    text(words)
        .size(12.0)
        .text_color_raw(soft_ink(&active_theme()))
        .single_line()
}

pub fn small(words: impl Into<String>) -> silka::widgets::Text {
    text(words)
        .size(11.0)
        .text_color_raw(soft_ink(&active_theme()))
}

pub fn strong(words: impl Into<String>) -> silka::widgets::Text {
    body(words).font_semibold()
}

/// One line that is cut off at the end of the room it has, instead of being
/// drawn over what is beside it.
pub fn cut(words: silka::widgets::Text) -> View {
    expanded(crate::area::filled(
        stack([View::from(words)])
            .alignment(silka::core::tree::Alignment::CENTER_START)
            .clip(),
    ))
    .into()
}

pub fn problem_text(words: impl Into<String>) -> silka::widgets::Text {
    text(words).size(11.0).text_color(ColorToken::Destructive)
}

/// `child` with exactly this height, and centred in it.
pub fn high(height: f32, child: impl Into<View>) -> View {
    constrained(
        BoxConstraints::new(0.0, f32::INFINITY, height, height),
        child,
    )
    .into()
}

pub fn wide(width: f32, child: impl Into<View>) -> View {
    constrained(BoxConstraints::new(width, width, 0.0, f32::INFINITY), child).into()
}

pub fn sized(width: f32, height: f32, child: impl Into<View>) -> View {
    constrained(BoxConstraints::tight(Size::new(width, height)), child).into()
}

pub fn gap(width: f32, height: f32) -> View {
    fixed(width, height).into()
}

pub fn edges(top: f32, right: f32, bottom: f32, left: f32) -> Insets {
    Insets {
        top,
        right,
        bottom,
        left,
    }
}

/// Things next to each other, in the middle of a line of `height`.
pub fn line(height: f32, spacing: f32, children: impl IntoIterator<Item = View>) -> View {
    high(
        height,
        row(children)
            .spacing(spacing)
            .main(MainAlign::Start)
            .cross(CrossAlign::Center),
    )
}

pub fn stretched(children: impl IntoIterator<Item = View>) -> View {
    column(children).cross(CrossAlign::Stretch).into()
}

fn clear() -> Color {
    Color::BLACK.with_alpha(0.0)
}

/// A square button with only a picture.
pub fn icon_tool(picture: Icon, name: &str, enabled: bool) -> Area {
    let t = active_theme();
    let ink = if enabled {
        t.color.label.with_alpha(t.color.label.a * 0.78)
    } else {
        t.color.disabled_label
    };
    area(name, sized(26.0, FIELD, center(picture.color_raw(ink)))).enabled(enabled)
}

pub fn press_tool(tool: Tool, name: &str, enabled: bool) -> Area {
    icon_tool(tool_icon(tool), name, enabled)
}

pub fn small_icon(name: IconName) -> Icon {
    icon(name).size_raw(14.0).decorative()
}

/// A button with a word on it.
pub fn push(label: &str, enabled: bool) -> Area {
    let t = active_theme();
    let ink = if enabled {
        t.color.label
    } else {
        t.color.disabled_label
    };
    let words = row([body(label).color(ink)])
        .cross(CrossAlign::Center)
        .main(MainAlign::Center)
        .padding(Insets::symmetric(10.0, 0.0));
    let fill = match t.appearance {
        Appearance::Light => Color::WHITE,
        Appearance::Dark => Color::hex(0x3A3A3E),
    };
    area(label, high(FIELD, words))
        .colors(fill, t.color.surface_hover, t.color.surface_pressed)
        .border(line_color(&t))
        .enabled(enabled)
}

/// Words to choose one of, in one well.
pub fn choices<T: Copy + PartialEq + 'static>(
    label: &str,
    options: &[(T, &str)],
    chosen: T,
    pick: impl Fn(T) + Clone + 'static,
) -> View {
    let t = active_theme();
    let well = match t.appearance {
        Appearance::Light => Color::hex(0xE6E6E9),
        Appearance::Dark => Color::hex(0x1E1E20),
    };
    let on = match t.appearance {
        Appearance::Light => Color::WHITE,
        Appearance::Dark => Color::hex(0x4A4A4F),
    };
    let parts = options.iter().map(|(value, title)| {
        let (value, pick) = (*value, pick.clone());
        let is = value == chosen;
        let words =
            body(*title)
                .size(12.0)
                .text_color_raw(if is { t.color.label } else { soft_ink(&t) });
        let part = area(
            *title,
            high(FIELD - 4.0, center(pad(Insets::symmetric(5.0, 0.0), words))),
        )
        .role(AccessRole::Tab)
        .selected(is)
        .radius(4.0)
        .on_press(move |_| pick(value));
        let part = if is { part.colors(on, on, on) } else { part };
        // As wide as its words at least, and the rest shared out.
        View::from(flexible(part))
    });
    high(
        FIELD,
        stack([crate::area::filled(
            row(parts)
                .spacing(1.0)
                .cross(CrossAlign::Stretch)
                .padding(Insets::all(2.0))
                .background(well)
                .corners(t.corners(6.0)),
        )])
        .label(label)
        .role(AccessRole::TabList),
    )
}

use silka::core::access::AccessRole;

/// A button that shows a value and opens a menu to change it.
pub fn popup_button(
    studio: &Studio,
    label: &str,
    shown: impl Into<View>,
    value: &str,
    entries: impl Fn() -> Vec<MenuEntry> + 'static,
    pick: impl Fn(&str) + Clone + 'static,
) -> Area {
    let t = active_theme();
    let studio = studio.clone();
    let inside = row([
        View::from(expanded(shown)),
        small_icon(IconName::ChevronDown)
            .size_raw(12.0)
            .color_raw(soft_ink(&active_theme()))
            .into(),
    ])
    .spacing(4.0)
    .cross(CrossAlign::Center)
    .padding(edges(0.0, 6.0, 0.0, 8.0));
    let fill = match t.appearance {
        Appearance::Light => Color::WHITE,
        Appearance::Dark => Color::hex(0x3A3A3E),
    };
    area(label, high(FIELD, inside))
        .value(value)
        .colors(fill, t.color.surface_hover, t.color.surface_hover)
        .border(line_color(&t))
        .on_down()
        .on_press(move |press: Press| {
            studio.popup_under(press.rect, entries(), pick.clone());
        })
}

/// One line to type in, for the panels.
pub fn input(value: impl Into<String>, label: &str) -> silka::widgets::TextField {
    let mut t = active_theme();
    // The hint in an empty field is too faint to read in the light theme.
    t.color.tertiary_label = pale_ink(&t);
    silka::widgets::text_field_in(&silka::widgets::active_fonts(), &t, value)
        .label(label)
        .min_height(FIELD)
        // A field only draws its text anew in another color when its layout
        // changes too; without this it is white on white after going from dark
        // to light.
        .padding(Insets::symmetric(
            7.0,
            if t.appearance.is_dark() { 3.001 } else { 3.0 },
        ))
        .corners(t.corners(5.0))
}

/// A field that belongs to the project. What is typed goes to `apply`, which
/// changes the project or says what is wrong; that is shown under the field.
pub fn bound_input(
    studio: &Studio,
    field: &str,
    label: &str,
    saved: String,
    placeholder: &str,
    apply: impl Fn(&str) -> Result<(), String> + 'static,
) -> View {
    let (shown, error) = studio.draft_of(field, saved);
    let (typing, done, key) = (studio.clone(), studio.clone(), field.to_string());
    let typed = input(shown, label)
        .key(field)
        .placeholder(placeholder)
        .on_change(move |text| typing.typed(&key, text, || apply(text)))
        .on_submit(move |_| done.finish_typing());
    with_error(typed.into(), error)
}

pub fn with_error(control: View, error: Option<String>) -> View {
    let mut parts = vec![control];
    if let Some(error) = error {
        parts.push(pad(edges(3.0, 0.0, 2.0, 2.0), problem_text(error)).into());
    }
    stretched(parts)
}

/// The title of a panel with its buttons.
pub fn panel_title(title: &str, tools: impl IntoIterator<Item = View>) -> View {
    let words = View::from(expanded(strong(title)));
    pad(
        edges(0.0, 6.0, 0.0, EDGE),
        line(32.0, 0.0, std::iter::once(words).chain(tools)),
    )
    .into()
}

/// A part of the inspector that can be folded away.
pub fn section(studio: &Studio, title: &str, rows: Vec<View>) -> View {
    let t = active_theme();
    let open = !studio.folded.with(|f| f.contains(title));
    let (folder, name) = (studio.clone(), title.to_string());
    let arrow = if open {
        IconName::ChevronDown
    } else {
        IconName::ChevronRight
    };
    let head = row([
        View::from(expanded(strong(title).size(12.0))),
        small_icon(arrow)
            .size_raw(12.0)
            .color_raw(pale_ink(&active_theme()))
            .into(),
    ])
    .cross(CrossAlign::Center)
    .padding(edges(0.0, EDGE, 0.0, EDGE));
    let head = area(title, high(28.0, head))
        .radius(0.0)
        .expanded(open)
        .on_press(move |_| {
            folder.folded.update(|f| {
                if !f.remove(&name) {
                    f.insert(name.clone());
                }
            });
        });
    let mut parts = vec![View::from(head)];
    if open {
        parts.push(
            column(rows)
                .spacing(5.0)
                .cross(CrossAlign::Stretch)
                .padding(edges(2.0, EDGE, 10.0, EDGE))
                .into(),
        );
    }
    parts.push(divider().color_raw(line_color(&t)).into());
    stretched(parts)
}

/// A name with its field, aligned with the ones above and below.
pub fn named(name: &str, control: impl Into<View>) -> View {
    row([
        // A long name takes a second line instead of losing its end.
        wide(
            NAMES,
            pad(edges(4.0, 0.0, 4.0, 0.0), small(name).size(12.0)),
        ),
        View::from(expanded(control)),
    ])
    .spacing(8.0)
    .cross(CrossAlign::Start)
    .into()
}

/// In the middle of the height, at the start of the line.
pub fn align_start(child: impl Into<View>) -> View {
    silka::core::view::align(child).center_start().into()
}

/// A switch the size of the other controls.
pub fn small_switch(name: &str, on: bool, change: impl Fn(bool) + 'static) -> View {
    let t = active_theme();
    let mut style = silka::widgets::switch::SwitchStyle::from_theme(&t);
    style.min_target = FIELD;
    style.track = Size::new(30.0, 18.0);
    let switch = silka::widgets::switch_only()
        .label(name)
        .style(style)
        .on(on)
        .on_change(change);
    high(FIELD, align_start(switch))
}

/// What a panel says when it has nothing to show.
pub fn nothing(title: &str, hint: &str) -> View {
    column([
        View::from(body(title).text_color_raw(soft_ink(&active_theme()))),
        small(hint).into(),
    ])
    .spacing(4.0)
    .cross(CrossAlign::Start)
    .padding(edges(16.0, EDGE, 16.0, EDGE))
    .into()
}

pub fn invisible() -> Color {
    clear()
}
