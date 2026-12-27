//! Buttons and everything a person can enter something in.

use std::rc::Rc;

use silka::core::date::Date;
use silka::core::signals::{untracked, use_signal, Signal};
use silka::core::view::item;
use silka::prelude::*;
use silka::theme::ControlToken;
use silka::widgets::date_picker::{DatePicker, DatePickerState};
use silka::widgets::menu::MenuState;
use silka::widgets::number_field::parse_number;
use silka::widgets::select::{Select, SelectIntent, SelectState};
use silka::widgets::ComboBox;
use studio_model::{Size, Value};

use super::look::{button_variant_of, icon_named, label_text};
use super::overlays::Popup;
use super::{is_enabled, number_of, shown_texts, text_of, texts_of, truthy};
use crate::parts::Part;
use crate::session::{put, Busy, InputState, Place, Session};

/// The rows of a dropdown that opens; the others are found by typing.
const SUGGESTIONS: usize = 60;

pub(super) fn button_view(session: &Session, part: &Rc<Part>, place: &Place) -> View {
    let t = active_theme();
    let label = text_of(session, part, place, "label");
    let variant = button_variant_of(&text_of(session, part, place, "variant"));
    let symbol = icon_named(&text_of(session, part, place, "icon"));
    let size = match text_of(session, part, place, "size").as_str() {
        "sm" => ControlToken::Sm,
        "lg" => ControlToken::Lg,
        _ => ControlToken::Md,
    };
    let height = t.control_of(size);
    let enabled = is_enabled(session, part, place);
    let waiting = !session.is_design()
        && place
            .key(part)
            .is_some_and(|key| session.busy(&key, "click").get() == Busy::Waiting);
    let press = {
        let (session, part, place) = (session.clone(), part.clone(), place.clone());
        move || session.fire(&part, &place, "click", None)
    };
    if part.kind == "icon_button" {
        let symbol = symbol.unwrap_or(IconName::Plus);
        let button = icon_button(symbol, label)
            .variant(variant)
            .disabled(!enabled || waiting)
            .on_press(press);
        let button = match size {
            ControlToken::Sm => button.sm(),
            ControlToken::Lg => button.lg(),
            _ => button,
        };
        let room = BoxConstraints::tight(silka::paint::Size::new(height, height));
        return constrained(room, button).into();
    }
    let busy = truthy(session, part, place, "busy") || waiting;
    let mut button = button_variant(label, variant)
        .size(size)
        .disabled(!enabled)
        .loading(busy)
        .on_press(press);
    if let Some(symbol) = symbol {
        button = button.icon(symbol);
    }
    controlled(height, button)
}

/// A control as tall as the theme draws it. Without this it would keep room
/// for a finger around it, and forms would look torn apart.
fn controlled(height: f32, control: impl Into<View>) -> View {
    constrained(
        BoxConstraints::new(0.0, f32::INFINITY, height, height),
        control,
    )
    .into()
}

/// Everything the parts of an input share.
struct Input<'a> {
    session: &'a Session,
    part: &'a Rc<Part>,
    place: &'a Place,
    label: String,
    enabled: bool,
    height: f32,
    /// `None` on the canvas, where nothing is entered.
    state: Option<InputState>,
}

impl Input<'_> {
    fn text(&self, key: &str) -> String {
        text_of(self.session, self.part, self.place, key)
    }

    fn number(&self, key: &str) -> Option<f64> {
        number_of(self.session, self.part, self.place, key)
    }

    fn value(&self) -> Value {
        self.session.value_of(self.part, self.place)
    }

    /// Something that takes what was entered.
    fn enter(&self) -> impl Fn(Value) + Clone + 'static {
        let (session, part, place) = (self.session.clone(), self.part.clone(), self.place.clone());
        move |value| session.enter(&part, &place, value)
    }

    fn fire(&self, event: &'static str) -> impl Fn() + 'static {
        let (session, part, place) = (self.session.clone(), self.part.clone(), self.place.clone());
        move || session.fire(&part, &place, event, None)
    }

    /// The text that is typed, for as long as it still stands for the value.
    fn typed(&self) -> Option<String> {
        self.state.and_then(|state| state.typed.get())
    }

    fn set_typed(&self) -> impl Fn(&str) + Clone + 'static {
        let state = self.state;
        move |text| {
            if let Some(state) = state {
                put(state.typed, Some(text.to_string()));
            }
        }
    }

    /// Shows the popup of this input above everything while it is open.
    fn popup(
        &self,
        open: bool,
        build: impl Fn() -> Vec<silka::widgets::overlay::OverlayBuilder> + 'static,
    ) {
        let Some(key) = self.place.key(self.part).filter(|_| open) else {
            return;
        };
        self.session.show_popup(Popup::new(key, build));
    }
}

pub(super) fn input(session: &Session, part: &Rc<Part>, place: &Place) -> View {
    let t = active_theme();
    let input = Input {
        session,
        part,
        place,
        label: text_of(session, part, place, "label"),
        enabled: is_enabled(session, part, place),
        height: t.control_of(ControlToken::Md),
        state: place
            .key(part)
            .filter(|_| !session.is_design())
            .map(|key| session.input(&key)),
    };
    let (control, labels_itself) = match part.kind.as_str() {
        "text_field" => (text_input(&input), false),
        "text_area" => (long_text(&input), false),
        "number_field" => (number_input(&input), false),
        "checkbox" | "switch" => (toggle(&input), true),
        "radio" => (radio_buttons(&input), false),
        "select" => (dropdown(&input), false),
        "combo_box" => (searchable(&input), false),
        "slider" => (slider_input(&input), false),
        "date_picker" => (date_input(&input), false),
        _ => (file_input(&input), false),
    };
    let mut parts: Vec<View> = Vec::new();
    if !labels_itself && !input.label.is_empty() {
        parts.push(
            silka::widgets::form::label(&input.label)
                // The control says its name itself.
                .announce(false)
                .required(truthy(session, part, place, "required"))
                .disabled(!input.enabled)
                .into(),
        );
    }
    parts.push(if part.layout.height == Size::Hug {
        control
    } else {
        item(control).grow(1.0).into()
    });
    let wrong = input.state.and_then(|state| state.wrong.get());
    let help = input.text("help");
    if let Some(wrong) = wrong {
        parts.push(label_text(
            &wrong,
            FontToken::Footnote,
            ColorToken::Destructive,
        ));
    } else if !help.is_empty() {
        parts.push(label_text(
            &help,
            FontToken::Footnote,
            ColorToken::SecondaryLabel,
        ));
    }
    if parts.len() == 1 {
        return parts.remove(0);
    }
    column(parts)
        .cross(CrossAlign::Stretch)
        .spacing(t.space(1.5))
        .into()
}

/// At most this many characters; 0 is no limit.
fn shortened(text: &str, most: usize) -> String {
    if most == 0 {
        text.into()
    } else {
        text.chars().take(most).collect()
    }
}

fn text_input(input: &Input<'_>) -> View {
    let mode = input.text("mode");
    let most = input.number("max_length").unwrap_or(0.0).max(0.0) as usize;
    let enter = input.enter();
    let submit = input.fire("submit");
    let mut field = text_field(input.value().to_text())
        .label(&input.label)
        .placeholder(input.text("placeholder"))
        .disabled(!input.enabled)
        .min_height(input.height)
        .masked(mode == "password")
        .on_change(move |text| enter(Value::Text(shortened(text, most))))
        .on_submit(move |_| submit());
    if mode == "search" {
        field = field.leading(
            icon(IconName::Search)
                .sm()
                .decorative()
                .color(ColorToken::SecondaryLabel),
        );
    }
    controlled(input.height, field)
}

fn long_text(input: &Input<'_>) -> View {
    let most = input.number("max_length").unwrap_or(0.0).max(0.0) as usize;
    let rows = input.number("rows").unwrap_or(4.0).clamp(1.0, 100.0) as usize;
    let enter = input.enter();
    text_area(input.value().to_text())
        .label(&input.label)
        .placeholder(input.text("placeholder"))
        .disabled(!input.enabled)
        .rows(rows)
        .on_change(move |text| enter(Value::Text(shortened(text, most))))
        .into()
}

fn number_input(input: &Input<'_>) -> View {
    let digits = input.number("decimals").unwrap_or(0.0).clamp(0.0, 6.0) as usize;
    let value = input.value().as_number();
    // `1.` and `1.0` are both 1, so what was typed stays as it is.
    let shown = match input.typed() {
        Some(typed) if parse_number(&typed) == value => typed,
        _ => value.map_or(String::new(), |value| format!("{value:.digits$}")),
    };
    let (enter, typed) = (input.enter(), input.set_typed());
    let submit = input.fire("submit");
    let mut field = number_field(shown)
        .label(&input.label)
        .placeholder(input.text("placeholder"))
        .step(
            input
                .number("step")
                .filter(|step| *step > 0.0)
                .unwrap_or(1.0),
        )
        .decimals(digits)
        .disabled(!input.enabled)
        .on_change(move |text| {
            typed(text);
            enter(parse_number(text).map_or(Value::Empty, Value::Number));
        })
        .on_submit(move |_| submit());
    let (min, max) = (input.number("min"), input.number("max"));
    if min.is_some() || max.is_some() {
        let min = min.unwrap_or(f64::MIN);
        field = field.range(min, max.unwrap_or(f64::MAX).max(min));
    }
    controlled(input.height, field)
}

fn toggle(input: &Input<'_>) -> View {
    let on = input.value() == Value::Bool(true);
    let enter = input.enter();
    let control: View = if input.part.kind == "checkbox" {
        checkbox(&input.label)
            .checked(on)
            .disabled(!input.enabled)
            .on_toggle(move |on| enter(Value::Bool(on)))
            .into()
    } else {
        switch(&input.label)
            .on(on)
            .disabled(!input.enabled)
            .on_toggle(move |on| enter(Value::Bool(on)))
            .into()
    };
    controlled(input.height, control)
}

fn radio_buttons(input: &Input<'_>) -> View {
    let t = active_theme();
    let options = texts_of(input.session, input.part, input.place, "options");
    let value = input.value().to_text();
    let enter = input.enter();
    let group = radio_group(shown_texts(input.session, &options))
        .label(&input.label)
        .selected(options.iter().position(|option| *option == value))
        .disabled(!input.enabled)
        .on_select(move |index| {
            if let Some(option) = options.get(index) {
                enter(Value::text(option));
            }
        });
    let style = group.resolved_style();
    let group = group.style(silka::widgets::RadioStyle {
        // Every option has the height of a line, not of a finger.
        min_target: input.height,
        ..style
    });
    if input.text("direction") == "horizontal" {
        controlled(input.height, group.horizontal().spacing_raw(t.space(4.0)))
    } else {
        group.vertical().spacing_raw(t.space(0.5)).into()
    }
}

// -- inputs with a popup ----------------------------------------------------

fn dropdown(input: &Input<'_>) -> View {
    let state = use_signal(SelectState::default);
    let choice = {
        let (session, part, place) = (
            input.session.clone(),
            input.part.clone(),
            input.place.clone(),
        );
        move || choice_of(&session, &part, &place, state)
    };
    let (trigger, open) = (choice().trigger(), state.get().open);
    input.popup(open, move || {
        if state.is_alive() {
            vec![choice().popup()]
        } else {
            Vec::new()
        }
    });
    controlled(input.height, trigger)
}

fn choice_of(
    session: &Session,
    part: &Rc<Part>,
    place: &Place,
    state: Signal<SelectState>,
) -> Select {
    let options = texts_of(session, part, place, "options");
    let value = session.value_of(part, place).to_text();
    let mut now = state.get();
    now.selected = options.iter().position(|option| *option == value);
    let placeholder = match text_of(session, part, place, "placeholder") {
        // A value that is not among the options is shown all the same.
        _ if !value.is_empty() && now.selected.is_none() => value,
        text if text.is_empty() => "Choose".into(),
        text => text,
    };
    let choice = select(shown_texts(session, &options))
        .label(text_of(session, part, place, "label"))
        .placeholder(placeholder)
        .disabled(!is_enabled(session, part, place))
        .state(now);
    let visible = choice.visible_rows();
    let (session, part, place) = (session.clone(), part.clone(), place.clone());
    choice.on_intent(move |intent| {
        let mut next = state.peek();
        next.selected = now.selected;
        next.apply(intent, options.len(), visible);
        state.set(next);
        if let SelectIntent::Commit(index) = intent {
            if let Some(option) = options.get(index) {
                session.enter(&part, &place, Value::text(option));
            }
        }
    })
}

fn searchable(input: &Input<'_>) -> View {
    let state = use_signal(MenuState::new);
    let combo = {
        let (session, part, place) = (
            input.session.clone(),
            input.part.clone(),
            input.place.clone(),
        );
        let typing = input.state;
        move || combo_of(&session, &part, &place, typing, state)
    };
    let field = combo().field();
    input.popup(state.with(|state| state.open), move || {
        if state.is_alive() {
            combo().overlays()
        } else {
            Vec::new()
        }
    });
    controlled(input.height, field)
}

fn combo_of(
    session: &Session,
    part: &Rc<Part>,
    place: &Place,
    typing: Option<InputState>,
    state: Signal<MenuState>,
) -> ComboBox {
    let options = texts_of(session, part, place, "options");
    let labels = shown_texts(session, &options);
    let value = session.value_of(part, place).to_text();
    let others = truthy(session, part, place, "allow_other");
    let typed = typing.and_then(|state| state.typed.get());
    let shown = typed
        .filter(|typed| value.is_empty() || value == value_for(typed, &options, &labels))
        .unwrap_or_else(|| session.project().project.shown(&value).to_string());
    let wanted = shown.trim().to_lowercase();
    let is_whole = labels.iter().any(|option| option.to_lowercase() == wanted);
    let found: Vec<String> = labels
        .iter()
        // Somebody who opens the list again wants to see the others, too.
        .filter(|option| is_whole || option.to_lowercase().contains(&wanted))
        .take(SUGGESTIONS)
        .cloned()
        .collect();
    let pick = {
        let (session, part, place) = (session.clone(), part.clone(), place.clone());
        let (options, labels) = (options.clone(), labels.clone());
        move |_: usize, option: &str| {
            if let Some(state) = typing {
                put(state.typed, None);
            }
            let value = value_for(option, &options, &labels);
            session.enter(&part, &place, Value::Text(value));
        }
    };
    let change = {
        let (session, part, place) = (session.clone(), part.clone(), place.clone());
        move |text: &str| {
            if let Some(state) = typing {
                put(state.typed, Some(text.to_string()));
            }
            let value = value_for(text, &options, &labels);
            let allowed = others || options.contains(&value);
            let value = if allowed { value } else { String::new() };
            session.enter(&part, &place, Value::Text(value));
        }
    };
    combo_box(shown)
        .key(format!("{}-combo", part.id))
        .label(text_of(session, part, place, "label"))
        .placeholder(text_of(session, part, place, "placeholder"))
        .disabled(!is_enabled(session, part, place))
        .suggestions(found)
        .bind(state)
        .on_change(change)
        .on_select(pick)
}

/// The option somebody means who typed what is shown for it, else the text.
fn value_for(typed: &str, options: &[String], labels: &[String]) -> String {
    let typed = typed.trim();
    let wanted = typed.to_lowercase();
    let is_it = |text: &String| text.to_lowercase() == wanted;
    let at = labels
        .iter()
        .position(is_it)
        .or_else(|| options.iter().position(is_it));
    at.and_then(|at| options.get(at))
        .map_or_else(|| typed.to_string(), String::clone)
}

fn day(text: &str) -> Option<Date> {
    if !studio_model::formula::is_date(text) {
        return None;
    }
    let mut parts = text.splitn(3, '-');
    Some(Date {
        year: parts.next()?.parse().ok()?,
        month: parts.next()?.parse().ok()?,
        day: parts.next()?.get(..2)?.parse().ok()?,
    })
}

fn date_input(input: &Input<'_>) -> View {
    let state = use_signal(DatePickerState::default);
    let picker = {
        let (session, part, place) = (
            input.session.clone(),
            input.part.clone(),
            input.place.clone(),
        );
        move || date_of(&session, &part, &place, state)
    };
    let (field, open) = (picker().field(), state.get().open);
    input.popup(open, move || {
        if state.is_alive() {
            vec![picker().panel()]
        } else {
            Vec::new()
        }
    });
    controlled(input.height, field)
}

fn date_of(
    session: &Session,
    part: &Rc<Part>,
    place: &Place,
    state: Signal<DatePickerState>,
) -> DatePicker {
    let today = day(&studio_model::formula::Moment::now().date_text());
    let today = today.unwrap_or_else(|| Date::from_days(0));
    let mut now = state.get();
    now.value = day(&session.value_of(part, place).to_text());
    let mut picker = date_picker(now)
        .key(format!("{}-date", part.id))
        .today(today)
        .label(text_of(session, part, place, "label"))
        .disabled(!is_enabled(session, part, place));
    let placeholder = text_of(session, part, place, "placeholder");
    if !placeholder.is_empty() {
        picker = picker.placeholder(placeholder);
    }
    if let Some(min) = day(&text_of(session, part, place, "min")) {
        picker = picker.min(min);
    }
    if let Some(max) = day(&text_of(session, part, place, "max")) {
        picker = picker.max(max);
    }
    let (session, part, place) = (session.clone(), part.clone(), place.clone());
    picker.on_intent(move |intent| {
        let mut next = state.peek();
        next.value = now.value;
        next.apply(intent, today);
        state.set(next);
        if next.value != now.value {
            let text = next.value.map_or(String::new(), |day| {
                format!("{:04}-{:02}-{:02}", day.year, day.month, day.day)
            });
            session.enter(&part, &place, Value::Text(text));
        }
    })
}

// -- the others -------------------------------------------------------------

fn slider_input(input: &Input<'_>) -> View {
    let t = active_theme();
    let min = input.number("min").unwrap_or(0.0);
    let max = input.number("max").unwrap_or(100.0).max(min + 1e-6);
    let step = input
        .number("step")
        .filter(|step| *step > 0.0)
        .unwrap_or(1.0);
    let value = input.value().as_number().unwrap_or(min).clamp(min, max);
    let enter = input.enter();
    let track = slider(value as f32)
        .range(min as f32..=max as f32)
        .step(step as f32)
        .label(&input.label)
        .disabled(!input.enabled)
        .on_change(move |value| {
            // The slider counts in small numbers; the value is a clean one.
            let steps = ((f64::from(value) - min) / step).round();
            let exact = (min + steps * step).min(max);
            enter(Value::Number((exact * 1e9).round() / 1e9));
        });
    if !truthy(input.session, input.part, input.place, "show_value") {
        return controlled(input.height, track);
    }
    controlled(
        input.height,
        row([
            View::from(item(track).grow(1.0).basis(0.0).shrink(1.0)),
            label_text(
                &Value::Number(value).to_text(),
                FontToken::Body,
                ColorToken::SecondaryLabel,
            ),
        ])
        .spacing(t.space(3.0))
        .cross(CrossAlign::Center),
    )
}

fn file_input(input: &Input<'_>) -> View {
    let path = input.value().to_text();
    let clear = input.enter();
    let browse = {
        let (session, part, place) = (
            input.session.clone(),
            input.part.clone(),
            input.place.clone(),
        );
        move || untracked(|| session.choose_file(&part, &place))
    };
    let mut field = file_field(&path)
        .label(&input.label)
        .disabled(!input.enabled)
        .on_browse(browse)
        .on_clear(move || clear(Value::text("")));
    let button = input.text("button_label");
    if !button.is_empty() {
        field = field.button_label(button);
    }
    let placeholder = input.text("placeholder");
    if !placeholder.is_empty() {
        field = field.placeholder(placeholder);
    }
    controlled(input.height, field)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_real_day_reaches_the_calendar() {
        let found = day("2024-02-29").unwrap();
        assert_eq!((found.year, found.month, found.day), (2024, 2, 29));
        for bad in ["", "2025-02-29", "tomorrow", "2025-13-01"] {
            assert!(day(bad).is_none(), "{bad}");
        }
        assert_eq!(shortened("añb", 2), "añ");
        assert_eq!(shortened("abc", 0), "abc");
    }
}
