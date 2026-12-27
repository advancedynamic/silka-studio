//! Tabs, links, menus, and the ways through a long list.

use std::rc::Rc;

use silka::core::access::AccessRole;
use silka::core::input::CursorIcon;
use silka::core::signals::use_signal;
use silka::core::view::{interactive, item};
use silka::paint::Insets;
use silka::prelude::*;
use silka::theme::ControlToken;
use silka::widgets::menu::{item as menu_item, Menu, MenuTriggerStyle};
use silka::widgets::ButtonState;
use studio_model::{Align, Size, Value};

use super::look::{button_variant_of, icon_named, label_text};
use super::overlays::Popup;
use super::{
    is_enabled, node, number_of, shown_texts, text_of, texts_of, visible_children, with_watchers,
};
use crate::parts::Part;
use crate::session::{put, Place, Session};

pub(super) fn tabs_view(session: &Session, part: &Rc<Part>, place: &Place) -> View {
    let t = active_theme();
    let (children, watchers) = visible_children(session, part, place);
    if children.is_empty() {
        return if session.is_design() {
            super::look::drop_here(part)
        } else {
            with_watchers(silka::core::view::fixed(0.0, 0.0).into(), watchers)
        };
    }
    // The number of a tab counts the hidden ones, too, so it never changes.
    let number = |child: &Rc<Part>| {
        let at = part.children.iter().position(|other| other.id == child.id);
        at.map_or(1.0, |at| at as f64 + 1.0)
    };
    let revealed = session.0.revealed.get().filter(|_| session.is_design());
    let revealed = revealed.and_then(|id| {
        let path = place.sheet.path(&id);
        children
            .iter()
            .position(|child| path.iter().any(|part| part.id == child.id))
    });
    let open = session.value_of(part, place).as_number().unwrap_or(1.0);
    let open = revealed
        .or_else(|| children.iter().position(|child| number(child) == open))
        .unwrap_or(0);

    let bar = tabs(children.iter().map(|child| {
        let title = session.prop(child, place, "title").to_text();
        tab(title)
            .key(child.id.clone())
            .disabled(!is_enabled(session, child, place))
    }))
    .selected(open);
    let bar = match text_of(session, part, place, "variant").as_str() {
        "segmented" => bar.segmented(),
        "enclosed" => bar.enclosed(),
        _ => bar.underline(),
    };
    let numbers: Vec<f64> = children.iter().map(number).collect();
    let bar = {
        let (session, part, place) = (session.clone(), part.clone(), place.clone());
        bar.on_select(move |index| {
            if let Some(number) = numbers.get(index) {
                session.enter(&part, &place, Value::Number(*number));
            }
        })
    };
    let content = node(session, &children[open], place, Align::Start);
    let mut content = item(content).align_self(CrossAlign::Stretch);
    if part.layout.height != Size::Hug {
        content = content.grow(1.0);
    }
    let gap = t.space((part.layout.gap as f32).max(3.0));
    let view = column([View::from(bar), content.into()])
        .cross(CrossAlign::Stretch)
        .spacing(gap);
    with_watchers(view.into(), watchers)
}

pub(super) fn link(session: &Session, part: &Rc<Part>, place: &Place) -> View {
    let t = active_theme();
    let content = text_of(session, part, place, "text");
    let enabled = is_enabled(session, part, place);
    let ink = if enabled {
        ColorToken::Accent
    } else {
        ColorToken::DisabledLabel
    };
    let (s, p, at) = (session.clone(), part.clone(), place.clone());
    interactive(
        text(&content)
            .text_color(ink)
            // The link says its name itself.
            .role(AccessRole::Container),
    )
    .role(AccessRole::Link)
    .label(content)
    .cursor(CursorIcon::Pointer)
    .corners(t.corners_of(RadiusToken::Sm))
    .focus_ring(t.space(0.5), t.color_of(ColorToken::FocusRing))
    .focusable(enabled)
    .disabled(!enabled)
    .on_press(move || {
        if s.is_design() {
            return;
        }
        s.fire(&p, &at, "click", None);
        let url = silka::core::signals::untracked(|| text_of(&s, &p, &at, "url"));
        if !url.trim().is_empty() {
            if let Err(failure) = crate::actions::open_link(&s, url.trim()) {
                s.say(failure.message, studio_model::Tone::Error);
            }
        }
    })
    .into()
}

pub(super) fn menu_view(session: &Session, part: &Rc<Part>, place: &Place) -> View {
    let t = active_theme();
    let state = use_signal(MenuState::new);
    let build = {
        let (session, part, place) = (session.clone(), part.clone(), place.clone());
        move || menu_of(&session, &part, &place, state)
    };
    let label = text_of(session, part, place, "label");
    let enabled = is_enabled(session, part, place);
    let variant = button_variant_of(&text_of(session, part, place, "variant"));
    let look = ButtonState {
        disabled: !enabled,
        ..ButtonState::default()
    };
    let style = variant.style(&t, look);
    let ink = variant.foreground(&t, look);
    let mut content: Vec<View> = Vec::new();
    if let Some(symbol) = icon_named(&text_of(session, part, place, "icon")) {
        content.push(icon(symbol).sm().decorative().color_raw(ink).into());
    }
    content.push(
        text(&label)
            .font_medium()
            .text_color_raw(ink)
            .single_line()
            .role(AccessRole::Container)
            .into(),
    );
    let content = row(content).spacing(t.space(1.5)).cross(CrossAlign::Center);
    let unstyled = build();
    let own = unstyled.trigger_style();
    let trigger = unstyled
        .style(MenuTriggerStyle {
            rest: style.rest,
            hover: style.hover,
            pressed: style.pressed,
            disabled: style.disabled,
            border: style.border,
            border_disabled: style.border_disabled,
            border_width: style.border_width,
            corners: style.corners,
            shadows: style.shadows,
            indicator_color: ink,
            padding: Insets::symmetric(t.space(3.0), 0.0),
            ..own
        })
        .trigger_with(content);
    if state.with(|state| state.open) {
        if let Some(key) = place.key(part) {
            session.show_popup(Popup::new(key, move || {
                if state.is_alive() {
                    build().overlays()
                } else {
                    Vec::new()
                }
            }));
        }
    }
    let height = t.control_of(ControlToken::Md);
    constrained(
        BoxConstraints::new(0.0, f32::INFINITY, height, height),
        trigger,
    )
    .into()
}

fn menu_of(session: &Session, part: &Rc<Part>, place: &Place, state: Signal<MenuState>) -> Menu {
    let items = texts_of(session, part, place, "items");
    let entries: Vec<_> = shown_texts(session, &items)
        .iter()
        .enumerate()
        .map(|(index, label)| menu_item(index.to_string(), label))
        .collect();
    let (s, p, at) = (session.clone(), part.clone(), place.clone());
    menu(entries)
        .key(format!("{}-menu", part.id))
        .label(text_of(session, part, place, "label"))
        .disabled(!is_enabled(session, part, place))
        .bind(state)
        .on_activate(move |index| {
            let chosen = index.parse().ok().and_then(|index: usize| items.get(index));
            if let Some(chosen) = chosen {
                choose(&s, &p, &at, chosen);
            }
        })
}

/// Keeps the clicked item as the `value` of a menu or breadcrumb.
fn choose(session: &Session, part: &Rc<Part>, place: &Place, chosen: &str) {
    if session.is_design() {
        return;
    }
    if let Some(key) = place.key(part) {
        put(session.pick(&key), Value::text(chosen));
        session.fire(part, place, "select", None);
    }
}

pub(super) fn breadcrumb_view(session: &Session, part: &Rc<Part>, place: &Place) -> View {
    let items = texts_of(session, part, place, "items");
    if items.is_empty() {
        return label_text("", FontToken::Body, ColorToken::SecondaryLabel);
    }
    let (s, p, at) = (session.clone(), part.clone(), place.clone());
    let trail =
        breadcrumb(shown_texts(session, &items).iter().map(crumb)).on_select(move |index| {
            if let Some(chosen) = items.get(index) {
                choose(&s, &p, &at, chosen);
            }
        });
    low(trail)
}

pub(super) fn pagination_view(session: &Session, part: &Rc<Part>, place: &Place) -> View {
    let pages = number_of(session, part, place, "pages").unwrap_or(1.0);
    let pages = pages.clamp(1.0, 1e9) as usize;
    let current = session.value_of(part, place).as_number().unwrap_or(1.0);
    let current = (current.max(1.0) as usize).min(pages);
    let (session, part, place) = (session.clone(), part.clone(), place.clone());
    low(pagination(current, pages).on_change(move |page| {
        session.enter(&part, &place, Value::Number(page as f64));
    }))
}

/// Without the room around it that a finger would need.
pub(super) fn low(control: impl Into<View>) -> View {
    let height = active_theme().control_of(ControlToken::Lg);
    constrained(
        BoxConstraints::new(0.0, f32::INFINITY, 0.0, height),
        control,
    )
    .into()
}
