//! The example rows as a grid that works like a spreadsheet: the arrows move,
//! typing replaces, Enter goes down, Tab goes on, and cells can be pasted.

use std::rc::Rc;

use silka::core::access::AccessRole;
use silka::core::clipboard;
use silka::core::input::{KeyCode, KeyEvent, Modifiers, NamedKey};
use silka::core::view::{pad, tagged};
use silka::prelude::*;
use silka::widgets::text_field::ArrowKeys;
use silka::widgets::ToastTone;
use studio_model::document::{Record, Value, VariableKind};
use studio_model::{DataSource, Field, SourceKind};

use super::editor::WIDTH;
use super::sheet::{cell_value, columns, next_key, rows_mut, rows_of, Sheet, MOST_ROWS};
use crate::area::area;
use crate::kit::*;
use crate::studio::Studio;

const TAG: &str = "rows grid";
const CELL: &str = "rows cell";
/// Rows that are drawn at once.
const PART: usize = 50;
const NUMBER: f32 = 40.0;

#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Cursor {
    pub row: usize,
    pub column: usize,
    /// What is typed in the cell now.
    pub typing: Option<String>,
}

fn shown(value: Option<&Value>) -> String {
    match value {
        None => String::new(),
        Some(Value::Bool(true)) => "yes".into(),
        Some(Value::Bool(false)) => "no".into(),
        Some(value @ (Value::List(_) | Value::Record(_))) => value.to_json().to_string(),
        Some(value) => value.to_text(),
    }
}

impl Studio {
    /// Changes one source. With `field` it is something that is being typed.
    pub(crate) fn change_source(
        &self,
        name: &str,
        field: Option<&str>,
        change: impl FnOnce(&mut DataSource),
    ) -> Result<(), String> {
        let Some(mut sources) = self.peek(|p| p.sources.clone()) else {
            return Ok(());
        };
        let Some(source) = sources.iter_mut().find(|s| s.name == name) else {
            return Ok(());
        };
        change(source);
        if field.is_none() {
            self.finish_typing();
        }
        self.edit_typing(
            field.unwrap_or("source"),
            "Change the data",
            vec![studio_model::Edit::SetSources { sources }],
        )
    }

    fn set_cell(&self, source: &str, row: usize, field: &Field, text: &str) {
        let value = cell_value(field.kind, text);
        let done = self.change_source(source, None, |source| {
            let rows = rows_mut(source);
            if rows.len() <= row {
                rows.push(Record::new());
            }
            if let Some(row) = rows.get_mut(row) {
                row.insert(field.name.clone(), value);
            }
        });
        self.tell(done);
    }

    /// Adds cells from the clipboard: at the chosen cell, or with new fields
    /// when there are none yet.
    pub(crate) fn paste_rows(&self, name: &str, text: &str, at: Option<(usize, usize)>) {
        let mut sheet = Sheet::read(text);
        if sheet.cells.is_empty() {
            self.say(
                ToastTone::Warning,
                "There are no cells to paste. Copy them in the spreadsheet first.",
            );
            return;
        }
        let Some(source) = self.peek(|p| p.source(name).cloned()).flatten() else {
            return;
        };
        let known = columns(&source);
        if !known.is_empty() {
            sheet.titled = sheet.names_any(&known);
        }
        let whole = known.is_empty() || sheet.titled || at.is_none();
        let mut count = 0;
        let done = self.change_source(name, None, |source| {
            if whole {
                count = take_sheet(source, &sheet, false);
                return;
            }
            // Into the grid from the chosen cell on, as a spreadsheet does it.
            let (row, column) = at.unwrap_or_default();
            let key = source.key_field.clone();
            let rows = rows_mut(source);
            for (i, line) in sheet.cells.iter().enumerate() {
                let at = row + i;
                if at >= MOST_ROWS {
                    break;
                }
                while rows.len() <= at {
                    let next = next_key(rows, &key);
                    rows.push(next.map(|n| (key.clone(), n)).into_iter().collect());
                }
                for (cell, field) in line.iter().zip(&known[column..]) {
                    rows[at].insert(field.name.clone(), cell_value(field.kind, cell));
                }
                count += 1;
            }
        });
        let failed = done.is_err();
        self.tell(done);
        if !failed {
            self.say(ToastTone::Success, rows_words(count, "pasted"));
        }
    }
}

pub(crate) fn rows_words(count: usize, done: &str) -> String {
    match count {
        1 => format!("1 row {done}"),
        n => format!("{n} rows {done}"),
    }
}

/// Puts the rows of a spreadsheet in a source, with the fields it does not have
/// yet. Gives how many rows there are.
pub(crate) fn take_sheet(source: &mut DataSource, sheet: &Sheet, replace: bool) -> usize {
    let mut fields = columns(source);
    if replace && matches!(source.kind, SourceKind::Sample(_)) {
        fields.clear();
        source.fields.clear();
    }
    let is_new = fields.is_empty();
    if sheet.titled || is_new {
        for field in sheet.fields() {
            let known = fields.iter().any(|f| {
                f.name == field.name
                    || (!f.title.is_empty() && f.title.eq_ignore_ascii_case(&field.title))
            });
            if !known {
                fields.push(field.clone());
                source.fields.push(field);
            }
        }
    }
    let mut new = sheet.rows(&fields);
    let key = source.key_field.clone();
    let rows = rows_mut(source);
    if replace {
        rows.clear();
    }
    new.truncate(MOST_ROWS.saturating_sub(rows.len()));
    let count = new.len();
    // Every row needs something that tells it apart from the others.
    if !key.is_empty() && !sheet.fields().iter().any(|f| f.name == key) {
        for mut row in new {
            if let Some(next) = next_key(rows, &key) {
                row.insert(key.clone(), next);
            }
            rows.push(row);
        }
        return count;
    }
    rows.extend(new);
    count
}

/// How wide a column is: enough for its name and most of its values.
fn width_of(field: &Field, rows: &[Record]) -> f32 {
    let name = field.name.chars().count().max(6);
    let longest = rows
        .iter()
        .take(PART)
        .filter_map(|row| row.get(&field.name))
        .map(|value| shown(Some(value)).chars().count())
        .max()
        .unwrap_or(0);
    (name.max(longest) as f32 * 7.2 + 24.0).clamp(80.0, 260.0)
}

/// Rows that are only looked at: an answer, or a part of a table of a server.
pub(crate) fn table_of(rows: &[Record], fields: &[Field], label: &str) -> View {
    let widths: Vec<f32> = fields.iter().map(|f| width_of(f, rows)).collect();
    let full = widths.iter().sum();
    let mut lines = vec![head(fields, &widths, 0.0, full)];
    for row_ in rows.iter().take(PART) {
        let cells = fields.iter().zip(&widths).map(|(field, width)| {
            let text = shown(row_.get(&field.name));
            sized(*width, ROW, cell_text(text, field.kind))
        });
        lines.push(row(cells).into());
        lines.push(rule(full));
    }
    let table = scroll_view(column(lines)).horizontal().focusable(false);
    let mut parts = vec![table.into()];
    if rows.len() > PART {
        parts.push(
            pad(
                edges(4.0, 8.0, 4.0, 8.0),
                small(format!("{} more rows are not shown.", rows.len() - PART)),
            )
            .into(),
        );
    }
    stack([stretched(parts)])
        .label(label)
        .role(AccessRole::Table)
        .into()
}

fn cell_text(text: String, kind: VariableKind) -> View {
    // A line break would push the text out of its row.
    let text: String = text.replace(['\n', '\r'], " ").chars().take(80).collect();
    let words = body(text).size(12.0);
    let inside: View = if kind == VariableKind::Number {
        silka::core::view::align(words).center_end().into()
    } else {
        align_start(words)
    };
    stack([crate::area::filled(pad(edges(0.0, 7.0, 0.0, 7.0), inside))])
        .clip()
        .into()
}

/// The line under a row. Inside something that scrolls sideways it needs a
/// width of its own.
fn rule(width: f32) -> View {
    let line = divider().color_raw(line_color(&active_theme()));
    sized(width, 1.0, line)
}

fn head(fields: &[Field], widths: &[f32], before: f32, full: f32) -> View {
    let t = active_theme();
    let fill = match t.appearance {
        Appearance::Light => silka::paint::Color::hex(0xEFEFF1),
        Appearance::Dark => silka::paint::Color::hex(0x35353A),
    };
    let mut cells = vec![gap(before, ROW)];
    cells.extend(fields.iter().zip(widths).map(|(field, width)| {
        let words = pad(
            edges(0.0, 7.0, 0.0, 7.0),
            small(&field.name).font_semibold().single_line(),
        );
        let words: View = if field.kind == VariableKind::Number {
            silka::core::view::align(words).center_end().into()
        } else {
            align_start(words)
        };
        sized(*width, ROW, stack([words]).clip())
    }));
    cells.push(gap(
        (full - before - widths.iter().sum::<f32>()).max(0.0),
        ROW,
    ));
    row(cells).background(fill).into()
}

/// The grid of a source with the buttons around it.
pub(crate) fn grid(studio: &Studio, source: &DataSource) -> View {
    let t = active_theme();
    let name = source.name.clone();
    let fields = Rc::new(columns(source));
    let rows = rows_of(source);
    let count = rows.len();
    let state = studio.data.cursor;
    let cursor = state.get();
    let page = (cursor.row / PART).min(count.saturating_sub(1) / PART);
    let from = page * PART;

    let mut tools: Vec<View> = Vec::new();
    {
        let (s, own, fields) = (studio.clone(), name.clone(), fields.clone());
        tools.push(
            push("Add a row", !fields.is_empty() && count < MOST_ROWS)
                .on_press(move |_| {
                    s.add_row(&own);
                    s.focus_on(TAG);
                })
                .into(),
        );
    }
    {
        let (s, own) = (studio.clone(), name.clone());
        tools.push(
            push("Paste from a spreadsheet", true)
                .on_press(move |_| {
                    let text = clipboard::read_text().unwrap_or_default();
                    s.paste_rows(&own, &text, None);
                })
                .into(),
        );
    }
    {
        let s = studio.clone();
        tools.push(
            push("Import a CSV file…", true)
                .on_press(move |_| s.open_sheet())
                .into(),
        );
    }
    if count > 0 {
        let (s, own, at) = (studio.clone(), name.clone(), cursor.row);
        tools.push(
            push("Remove the row", at < count)
                .on_press(move |_| s.remove_row(&own, at))
                .into(),
        );
        tools.push(expanded(gap(0.0, 0.0)).into());
        tools.push(faint(rows_words(count, "").trim()).into());
    }
    let tools = pad(
        edges(0.0, 0.0, 6.0, 0.0),
        row(tools).spacing(6.0).cross(CrossAlign::Center),
    );

    if fields.is_empty() {
        return stretched([
            tools.into(),
            nothing(
                "No fields yet",
                "Add the fields first, or paste cells from a spreadsheet: its first line gives the \
                 names.",
            ),
        ]);
    }
    if count == 0 {
        return stretched([
            tools.into(),
            nothing(
                "No example rows yet",
                "They fill the page while you design it. Type a few, or paste them from a \
                 spreadsheet.",
            ),
        ]);
    }

    let widths: Vec<f32> = fields.iter().map(|f| width_of(f, rows)).collect();
    // As wide as the editor, less the room at its sides and the border.
    let room = WIDTH.min(studio.data.window.get().width - 48.0) - 44.0;
    let full = room.max(NUMBER + widths.iter().sum::<f32>());
    let mut lines = vec![head(&fields, &widths, NUMBER, full)];
    for (i, row_) in rows.iter().enumerate().skip(from).take(PART) {
        let mut cells = vec![sized(
            NUMBER,
            ROW,
            center(small(format!("{}", i + 1)).text_color_raw(pale_ink(&t))),
        )];
        for (column, (field, width)) in fields.iter().zip(&widths).enumerate() {
            let here = cursor.row == i && cursor.column == column;
            let text = shown(row_.get(&field.name));
            let label = format!("{}, row {}", field.name, i + 1);
            let typing = cursor.typing.clone().filter(|_| here);
            let inside: View = match typing {
                Some(typing) => {
                    let (s, own, field) = (studio.clone(), name.clone(), field.clone());
                    let taken = typing.clone();
                    tagged(
                        CELL,
                        input(typing, &label)
                            .key(format!("cell {i} {column}"))
                            .arrow_keys(ArrowKeys::Bubble)
                            .min_height(ROW)
                            .on_change(move |text| {
                                let text = text.to_string();
                                state.update(|c| c.typing = Some(text));
                            })
                            .on_submit(move |_| {
                                s.set_cell(&own, i, &field, &taken);
                                state.set(Cursor {
                                    row: (i + 1).min(count - 1),
                                    column,
                                    typing: None,
                                });
                                s.focus_on(TAG);
                            }),
                    )
                }
                None => {
                    let s = studio.clone();
                    let fill = if here { chosen_color(&t) } else { invisible() };
                    let full = text.clone();
                    let (own, fields) = (name.clone(), fields.clone());
                    area(label, cell_text(text.clone(), field.kind))
                        .role(AccessRole::Cell)
                        .value(text)
                        .selected(here)
                        .focusable(false)
                        .radius(0.0)
                        .colors(fill, fill, fill)
                        .on_press(move |press| {
                            s.keep_cell(&own, &fields);
                            let twice = press.clicks >= 2;
                            state.set(Cursor {
                                row: i,
                                column,
                                typing: twice.then(|| full.clone()),
                            });
                            s.focus_on(if twice { CELL } else { TAG });
                        })
                        .into()
                }
            };
            cells.push(sized(*width, ROW, inside));
        }
        lines.push(row(cells).into());
        lines.push(rule(full));
    }
    let table = scroll_view(column(lines)).horizontal().focusable(false);

    let keys = {
        let (s, own, fields) = (studio.clone(), name.clone(), fields.clone());
        move |key: &KeyEvent| s.grid_key(&own, &fields, count, key)
    };
    let body = tagged(
        TAG,
        area(format!("Rows of {name}"), table)
            .role(AccessRole::Table)
            .radius(0.0)
            .quiet()
            .border(line_color(&t))
            .on_key(keys),
    );
    let mut parts = vec![tools.into(), body];
    if count > PART {
        let turn = |words: &'static str, to: usize, on: bool| -> View {
            push(words, on)
                .on_press(move |_| {
                    state.set(Cursor {
                        row: to,
                        ..Cursor::default()
                    });
                })
                .into()
        };
        parts.push(
            pad(
                edges(6.0, 0.0, 0.0, 0.0),
                row([
                    turn("Rows before", from.saturating_sub(PART), page > 0),
                    turn("Rows after", from + PART, from + PART < count),
                    faint(format!("{} to {}", from + 1, (from + PART).min(count))).into(),
                ])
                .spacing(6.0)
                .cross(CrossAlign::Center),
            )
            .into(),
        );
    }
    parts.push(
        pad(
            edges(6.0, 0.0, 0.0, 0.0),
            small(
                "The arrow keys move, typing replaces, Enter changes a cell. Cells copied in a \
                 spreadsheet can be pasted where you are.",
            ),
        )
        .into(),
    );
    stretched(parts)
}

impl Studio {
    fn add_row(&self, name: &str) {
        let mut at = 0;
        let done = self.change_source(name, None, |source| {
            let mut new = Record::new();
            for field in columns(source) {
                if field.name != source.key_field {
                    new.insert(field.name, cell_value(field.kind, ""));
                }
            }
            let key = source.key_field.clone();
            let rows = rows_mut(source);
            if let Some(next) = next_key(rows, &key) {
                new.insert(key, next);
            }
            rows.push(new);
            at = rows.len() - 1;
        });
        self.tell(done);
        self.data.cursor.set(Cursor {
            row: at,
            ..Cursor::default()
        });
    }

    fn remove_row(&self, name: &str, at: usize) {
        let mut left = 0;
        let done = self.change_source(name, None, |source| {
            let rows = rows_mut(source);
            if at < rows.len() {
                rows.remove(at);
            }
            left = rows.len();
        });
        self.tell(done);
        self.data.cursor.update(|c| {
            c.row = at.min(left.saturating_sub(1));
            c.typing = None;
        });
        self.focus_on(TAG);
    }

    /// Takes over what is typed in a cell when the user goes elsewhere.
    fn keep_cell(&self, name: &str, fields: &[Field]) {
        let cursor = self.data.cursor.peek();
        if let (Some(text), Some(field)) = (&cursor.typing, fields.get(cursor.column)) {
            self.set_cell(name, cursor.row, field, text);
        }
    }

    fn grid_key(&self, name: &str, fields: &[Field], count: usize, key: &KeyEvent) -> bool {
        let state = self.data.cursor;
        let now = state.peek();
        let (rows, columns) = (count.max(1), fields.len().max(1));
        let shift = key.modifiers.contains(Modifiers::SHIFT);
        let go = |row: usize, column: usize| {
            self.keep_cell(name, fields);
            state.set(Cursor {
                row,
                column,
                typing: None,
            });
            self.focus_on(TAG);
            true
        };
        let edit = |text: String| {
            state.update(|c| c.typing = Some(text));
            self.focus_on(CELL);
            true
        };
        let field = fields.get(now.column);
        let text = || {
            self.peek(|p| {
                let row = rows_of(p.source(name)?).get(now.row)?;
                Some(shown(row.get(&field?.name)))
            })
            .flatten()
            .unwrap_or_default()
        };
        let typing = now.typing.is_some();
        match &key.code {
            KeyCode::Named(NamedKey::ArrowUp) => go(now.row.saturating_sub(1), now.column),
            KeyCode::Named(NamedKey::ArrowDown) => go((now.row + 1).min(rows - 1), now.column),
            KeyCode::Named(NamedKey::ArrowLeft) if !typing => {
                go(now.row, now.column.saturating_sub(1))
            }
            KeyCode::Named(NamedKey::ArrowRight) if !typing => {
                go(now.row, (now.column + 1).min(columns - 1))
            }
            // Outside the cells Tab goes on to the next control.
            KeyCode::Named(NamedKey::Tab) => {
                let at = now.row * columns + now.column;
                let last = rows * columns - 1;
                match shift {
                    false if at < last => go((at + 1) / columns, (at + 1) % columns),
                    true if at > 0 => go((at - 1) / columns, (at - 1) % columns),
                    _ => {
                        self.keep_cell(name, fields);
                        state.update(|c| c.typing = None);
                        false
                    }
                }
            }
            KeyCode::Named(NamedKey::Escape) if typing => {
                state.update(|c| c.typing = None);
                self.focus_on(TAG);
                true
            }
            KeyCode::Named(NamedKey::Enter) if !typing => edit(text()),
            KeyCode::Named(NamedKey::Delete | NamedKey::Backspace) if !typing => {
                if let Some(field) = field {
                    self.set_cell(name, now.row, field, "");
                }
                true
            }
            KeyCode::Character('v') if !typing && key.modifiers.is_exactly(Modifiers::COMMAND) => {
                let text = clipboard::read_text().unwrap_or_default();
                self.paste_rows(name, &text, Some((now.row, now.column)));
                true
            }
            KeyCode::Character('c') if !typing && key.modifiers.is_exactly(Modifiers::COMMAND) => {
                clipboard::write_text(&text());
                true
            }
            KeyCode::Character(c)
                if !typing
                    && (key.modifiers.is_empty() || key.modifiers.is_exactly(Modifiers::SHIFT)) =>
            {
                edit(key.text.clone().unwrap_or_else(|| c.to_string()))
            }
            _ => false,
        }
    }
}
