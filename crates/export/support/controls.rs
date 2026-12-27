//! Small helpers for the look of the pages.

use silka::core::date::Date;
use silka::core::view::item;
use silka::prelude::*;
use silka::text::{TextAlign, TextStyle};
use silka::widgets::combo_box::ComboBox;
use silka::widgets::date_picker::{DatePicker, DatePickerState};
use silka::widgets::select::{Select, SelectState};
use silka::widgets::NumberField;

use super::formula::{format, Value};
use super::inputs::Input;

/// A control with its name above it and a help text or a problem below it.
pub fn labelled(label: impl Into<String>, required: bool, control: impl Into<View>) -> Labelled {
    Labelled {
        label: label.into(),
        required,
        control: control.into(),
        help: String::new(),
        error: None,
    }
}

pub struct Labelled {
    label: String,
    required: bool,
    control: View,
    help: String,
    error: Option<String>,
}

impl Labelled {
    pub fn help(mut self, help: impl Into<String>) -> Self {
        self.help = help.into();
        self
    }

    pub fn error(mut self, error: Option<String>) -> Self {
        self.error = error;
        self
    }
}

impl From<Labelled> for View {
    fn from(field: Labelled) -> View {
        let mut view = div().gap_1();
        if !field.label.is_empty() {
            let mark = if field.required { " *" } else { "" };
            view = view.child(
                text(format!("{}{mark}", field.label))
                    .font(FontToken::Subheadline)
                    .text_color(ColorToken::Label),
            );
        }
        view = view.child(field.control);
        let below = match field.error {
            Some(error) => Some((error, ColorToken::Destructive)),
            None if !field.help.is_empty() => Some((field.help, ColorToken::SecondaryLabel)),
            None => None,
        };
        if let Some((line, color)) = below {
            view = view.child(text(line).font(FontToken::Footnote).text_color(color));
        }
        view.into()
    }
}

/// Shares the free space of a row or column with the others that do.
pub fn fill(view: impl Into<View>) -> View {
    expanded(view).into()
}

/// As wide as its column, or as high as its row.
pub fn stretch(view: impl Into<View>) -> View {
    item(view).align_self(CrossAlign::Stretch).into()
}

/// This many points wide.
pub fn wide(width: f32, view: impl Into<View>) -> View {
    constrained(BoxConstraints::new(width, width, 0.0, f32::INFINITY), view).into()
}

/// This many points high.
pub fn high(height: f32, view: impl Into<View>) -> View {
    constrained(
        BoxConstraints::new(0.0, f32::INFINITY, height, height),
        view,
    )
    .into()
}

/// This many points wide at most.
pub fn at_most(width: f32, view: impl Into<View>) -> View {
    constrained(BoxConstraints::new(0.0, width, 0.0, f32::INFINITY), view).into()
}

/// All of the free width, but this many points at most. The parent may not
/// stretch it.
pub fn up_to(width: f32, view: impl Into<View>) -> View {
    wide(width, view)
}

/// The texts of a list, for the options of an input. A single text is read as
/// a list with commas.
pub fn texts(list: impl Into<Value>) -> Vec<String> {
    match list.into() {
        Value::List(items) => items.iter().map(Value::to_string).collect(),
        one => one
            .to_string()
            .split(',')
            .map(|text| text.trim().to_string())
            .filter(|text| !text.is_empty())
            .collect(),
    }
}

/// For a control that gives the position of an option: gives its text instead.
pub fn with_name(names: Vec<String>, chosen: impl Fn(String) + 'static) -> impl Fn(usize) {
    move |index| {
        if let Some(name) = names.get(index) {
            chosen(name.clone());
        }
    }
}

/// A control with its number next to it.
pub fn with_number(number: f64, control: impl Into<View>) -> View {
    div()
        .flex_row()
        .items_center()
        .gap_3()
        .child(fill(control))
        .child(text(Value::from(number).to_string()).text_color(ColorToken::SecondaryLabel))
        .into()
}

/// A text whose lines are centred, or against the end.
pub fn aligned(align: TextAlign) -> TextStyle {
    TextStyle::new().align(align)
}

/// An input for a number. While somebody types, it shows what they typed.
pub fn number_input(
    input: Input<Option<f64>, String>,
    value: Option<f64>,
    decimals: usize,
    changed: impl Fn(Option<f64>) + 'static,
) -> NumberField {
    let typed = input.popup.get();
    let shown = match value {
        _ if read_number(&typed) == value && !typed.is_empty() => typed,
        Some(value) => format!("{value:.decimals$}"),
        None => String::new(),
    };
    number_field(shown)
        .decimals(decimals)
        .on_change(move |text| {
            input.popup.set(text.to_string());
            changed(read_number(text));
        })
}

impl Input<Option<f64>, String> {
    /// Something was typed that is no number, such as `12,`.
    pub fn is_unreadable(self) -> bool {
        let typed = self.popup.get();
        !typed.trim().is_empty() && read_number(&typed).is_none()
    }
}

fn read_number(text: &str) -> Option<f64> {
    let number: f64 = text.trim().parse().ok()?;
    number.is_finite().then_some(number)
}

/// The name of a file without its folder.
pub fn file_name(path: &str) -> String {
    let name = std::path::Path::new(path).file_name();
    name.unwrap_or_default().to_string_lossy().into_owned()
}

/// A dropdown that shows `value`. Choosing gives the text of the option.
pub fn dropdown(
    key: impl Into<String>,
    input: Input<String, SelectState>,
    options: Vec<String>,
    value: &str,
    chosen: impl Fn(String) + 'static,
) -> Select {
    let selected = options.iter().position(|option| option == value);
    select(options.clone())
        .key(key.into())
        .bind(input.popup)
        .selected(selected)
        .on_select(move |index| {
            if let Some(option) = options.get(index) {
                chosen(option.clone());
            }
        })
}

/// A text field that offers the options that contain what is typed.
pub fn autocomplete(
    key: impl Into<String>,
    input: Input<String, MenuState>,
    options: Vec<String>,
    value: &str,
    chosen: impl Fn(String) + 'static,
) -> ComboBox {
    let typed = value.trim().to_lowercase();
    let known = options.iter().any(|option| option == value);
    let matching: Vec<String> = options
        .into_iter()
        // With a chosen option the whole list is offered again.
        .filter(|option| known || option.to_lowercase().contains(&typed))
        .collect();
    let chosen = std::rc::Rc::new(chosen);
    let picked = chosen.clone();
    combo_box(value)
        .key(key)
        .bind(input.popup)
        .suggestions(matching)
        .on_change(move |text| chosen(text.to_string()))
        .on_select(move |_, text| picked(text.to_string()))
}

/// A date picker that shows `value`, a date such as `2026-12-31`.
pub fn date_field(
    key: impl Into<String>,
    input: Input<String, DatePickerState>,
    value: &str,
    chosen: impl Fn(String) + 'static,
) -> DatePicker {
    let current = read_date(value);
    let today = today();
    let mut state = input.popup.get();
    state.value = current;
    date_picker(state)
        .key(key.into())
        .today(today)
        .on_intent(move |intent| {
            let after = input.popup.update(|state| {
                state.value = current;
                state.apply(intent, today);
                state.value
            });
            if after != current {
                chosen(after.map(write_date).unwrap_or_default());
            }
        })
}

/// The date at the start of a text, if there is one.
pub fn read_date(text: &str) -> Option<Date> {
    let date = chrono::NaiveDate::parse_from_str(text.trim().get(..10)?, "%Y-%m-%d").ok()?;
    use chrono::Datelike;
    Some(Date::new(date.year(), date.month(), date.day()))
}

fn write_date(date: Date) -> String {
    format!("{:04}-{:02}-{:02}", date.year, date.month, date.day)
}

fn today() -> Date {
    use chrono::Datelike;
    let today = chrono::Local::now();
    Date::new(today.year(), today.month(), today.day())
}

/// A value for a cell or a key figure. One that does not fit the format is
/// shown as it is.
pub fn shown(value: impl Into<Value>, style: &str) -> String {
    let value = value.into();
    format(&value, style, crate::app::CURRENCY).unwrap_or_else(|_| value.to_string())
}

/// Adds something to a view, if there is something.
pub fn when_some<V, T>(view: V, value: Option<T>, add: impl FnOnce(V, T) -> V) -> V {
    match value {
        Some(value) => add(view, value),
        None => view,
    }
}

/// The sentence in the middle of a table or list without rows.
pub fn nothing_here(message: String) -> View {
    center(
        text(message)
            .font(FontToken::Callout)
            .text_color(ColorToken::SecondaryLabel),
    )
    .into()
}
