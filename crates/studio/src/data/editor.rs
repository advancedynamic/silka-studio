//! One data source in a large dialog: its settings, its fields and its example
//! rows.

use silka::core::view::pad;
use silka::prelude::*;
use silka::widgets::menu::item;
use studio_model::document::VariableKind;
use studio_model::editor::Edit;
use studio_model::names::clean_name;
use studio_model::source::is_table_name;
use studio_model::{DataSource, Field, SourceKind};

use super::grid::{grid, rows_words, take_sheet};
use super::sheet::{rows_mut, rows_of, Sheet, MOST_ROWS};
use super::{database, service, SheetForm, Tab};
use crate::data::measure::measured;
use crate::files::Pick;
use crate::kit::*;
use crate::studio::Studio;

pub(crate) const TITLE: &str = "Data source";
pub(crate) const WIDTH: f32 = 900.0;

/// The height of the content of a large dialog, for the window as it is.
pub(crate) fn room(studio: &Studio) -> f32 {
    let window = studio.data.window.get();
    (window.height - 200.0).clamp(240.0, 560.0)
}

/// A large dialog whose content scrolls, with something above it that stays.
pub(crate) fn frame(studio: &Studio, top: Vec<View>, body: View) -> View {
    frame_with(studio, top, body, None)
}

/// The same, with something below that stays in sight too: the buttons that
/// try what is filled in, and what came of it.
fn frame_with(studio: &Studio, top: Vec<View>, body: View, foot: Option<View>) -> View {
    let window = studio.data.window;
    let mut top = top;
    if !top.is_empty() {
        // Without a line, what scrolls seems to run into the tabs.
        top.push(gap(0.0, 8.0));
        top.push(divider().color_raw(line_color(&active_theme())).into());
    }
    let mut parts: Vec<View> = vec![
        stretched(top),
        expanded(scroll_view(pad(edges(8.0, 12.0, 12.0, 0.0), body)).focusable(false)).into(),
    ];
    if let Some(foot) = foot {
        parts.push(divider().color_raw(line_color(&active_theme())).into());
        parts.push(pad(edges(8.0, 0.0, 0.0, 0.0), foot).into());
    }
    measured(high(room(studio), stretched(parts)), window)
}

/// As wide as this, also where the room would stretch it.
pub(crate) fn kept(width: f32, child: impl Into<View>) -> View {
    row([wide(width, child)]).into()
}

/// A button that chooses a file; `then` gets where it is.
pub(crate) fn choose_file(
    studio: &Studio,
    kind: Pick,
    then: impl Fn(&str) + Clone + 'static,
) -> View {
    let studio = studio.clone();
    push("Choose a file…", true)
        .on_press(move |_| {
            let then = then.clone();
            let start = studio.default_place();
            studio.ask(kind, "Choose a file", start, move |file| {
                then(&file.display().to_string());
            });
        })
        .into()
}

/// A part with a title, for the settings in a large dialog.
pub(crate) fn part(title: &str, help: &str, rows: Vec<View>) -> View {
    let mut parts = vec![View::from(strong(title))];
    if !help.is_empty() {
        parts.push(small(help).into());
        parts.push(gap(0.0, 2.0));
    }
    parts.extend(rows);
    pad(
        edges(0.0, 0.0, 14.0, 0.0),
        column(parts).spacing(5.0).cross(CrossAlign::Stretch),
    )
    .into()
}

impl Studio {
    /// Opens the full-size editor of a source.
    pub fn edit_source(&self, name: &str) {
        let Some(source) = self.peek(|p| p.source(name).cloned()).flatten() else {
            return;
        };
        self.finish_typing();
        self.data.start_over();
        self.data.editing.set(Some(name.into()));
        self.data.tab.set(match source.kind {
            SourceKind::Rest(_) | SourceKind::Database(_) => Tab::Settings,
            SourceKind::Table(_) => Tab::Fields,
            SourceKind::Sample(_) => Tab::Rows,
        });
        self.open_panel(TITLE, WIDTH, view);
    }

    /// Shows the form that takes a CSV file.
    pub(crate) fn open_sheet(&self) {
        self.data.sheet.set(Some(SheetForm::default()));
    }

    /// Changes the example rows and the fields from the open form.
    fn take_form(&self, name: &str) {
        let Some(form) = self.data.sheet.peek() else {
            return;
        };
        let sheet = form.sheet();
        let mut count = 0;
        let done = self.change_source(name, None, |source| {
            count = take_sheet(source, &sheet, form.replace);
        });
        let failed = done.is_err();
        self.tell(done);
        if !failed {
            self.data.sheet.set(None);
            self.data.cursor.set(super::grid::Cursor::default());
            self.data.tab.set(Tab::Rows);
            self.say(
                silka::widgets::ToastTone::Success,
                rows_words(count, "imported"),
            );
        }
    }
}

/// A place on this computer that was typed instead of the text itself, as
/// `Copy as path` gives it. The text stays what it is when there is no such
/// file.
pub(crate) fn text_or_file(typed: &str) -> Result<String, String> {
    let line = typed.trim().trim_matches(['"', '\'']);
    let is_place = !line.contains('\n')
        && (line.starts_with('/')
            || line.starts_with("~/")
            // A drive or a shared folder of Windows.
            || line.get(1..3) == Some(":\\")
            || line.starts_with("\\\\"));
    if !is_place {
        return Ok(typed.into());
    }
    let path = match line.strip_prefix("~/") {
        Some(rest) => match std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
            Some(home) => std::path::PathBuf::from(home).join(rest),
            None => line.into(),
        },
        None => line.into(),
    };
    let size = std::fs::metadata(&path)
        .ok()
        .filter(|about| about.is_file())
        .map(|about| about.len())
        .ok_or("There is no file at this place. Check what you typed.")?;
    if size > 20 << 20 {
        return Err("This file is too large. The most is 20 MB.".into());
    }
    let bytes = std::fs::read(&path).map_err(|_| "This file cannot be opened.")?;
    Ok(match String::from_utf8(bytes) {
        Ok(text) => text,
        // Older versions of Excel write the letters of Western Europe so.
        Err(error) => error.into_bytes().iter().map(|b| *b as char).collect(),
    })
}

pub(crate) fn view(cx: &BuildCtx) -> View {
    let studio: Studio = cx.expect_env();
    let name = studio.data.editing.get().unwrap_or_default();
    let Some(source) = studio.read(|p| p.source(&name).cloned()).flatten() else {
        return nothing(
            "This data is gone",
            "It was removed or undone. Close this and open another one.",
        );
    };
    let tab = studio.data.tab.get();
    let (kind, _, about) = super::about(&source);
    let s = studio.clone();
    let from = name.clone();
    let named_field = bound_input(
        &studio,
        "source name",
        "Name of this data",
        name.clone(),
        "",
        move |to| {
            // The dialog follows the source under its new name.
            let clean = clean_name(to);
            s.edit_typing(
                "source name",
                "Rename",
                vec![Edit::RenameSource {
                    from: from.clone(),
                    to: to.into(),
                }],
            )?;
            let known = |name: &str| s.peek(|p| p.source(name).is_some()) == Some(true);
            if known(&clean) {
                s.data.editing.set(Some(clean));
            }
            Ok(())
        },
    );
    let tabs: Vec<(Tab, &str)> = match &source.kind {
        SourceKind::Rest(_) => vec![
            (Tab::Settings, "Service"),
            (Tab::Requests, "Requests"),
            (Tab::Fields, "Fields"),
            (Tab::Rows, "Example rows"),
        ],
        SourceKind::Database(_) => vec![
            (Tab::Settings, "Connection"),
            (Tab::Tables, "Tables"),
            (Tab::Requests, "Queries"),
            (Tab::Fields, "Fields"),
            (Tab::Rows, "Example rows"),
        ],
        SourceKind::Table(_) => vec![(Tab::Fields, "Fields"), (Tab::Rows, "Example rows")],
        SourceKind::Sample(_) => vec![(Tab::Rows, "Rows"), (Tab::Fields, "Fields")],
    };
    let turn = studio.clone();
    let bar = choices("Parts of this data", &tabs, tab, move |tab| {
        turn.finish_typing();
        turn.data.sheet.set_if_changed(None);
        turn.data.tab.set_if_changed(tab);
    });
    let make = {
        let (s, name) = (studio.clone(), name.clone());
        push("Make a page from this data", true).on_press(move |_| s.make_page(&name))
    };
    let top = vec![
        row([
            wide(220.0, named_field),
            pad(
                edges(4.0, 0.0, 0.0, 0.0),
                faint(format!("{kind} · {about}")),
            )
            .into(),
            expanded(gap(0.0, 0.0)).into(),
            make.into(),
        ])
        .spacing(10.0)
        .cross(CrossAlign::Start)
        .into(),
        gap(0.0, 8.0),
        row([wide(tabs.len() as f32 * 108.0, bar)]).into(),
    ];
    let mut foot = None;
    let body = match (tab, &source.kind) {
        (Tab::Rows, _) => match studio.data.sheet.get() {
            Some(form) => sheet_form(&studio, &source, &form),
            None => grid(&studio, &source),
        },
        (Tab::Fields, _) => fields(&studio, &source),
        (Tab::Settings, SourceKind::Rest(rest)) => service::settings(&studio, &source, rest),
        (_, SourceKind::Rest(rest)) => service::requests(cx, &studio, &source, rest),
        (Tab::Settings, SourceKind::Database(base)) => {
            foot = Some(database::trial(&studio, base));
            database::connection(&studio, &source, base)
        }
        (Tab::Tables, SourceKind::Database(base)) => database::tables(&studio, &source, base),
        (_, SourceKind::Database(base)) => database::queries(&studio, &source, base),
        _ => fields(&studio, &source),
    };
    frame_with(&studio, top, body, foot)
}

/// The form for a CSV file, with the rows as they would come in.
fn sheet_form(studio: &Studio, source: &DataSource, form: &SheetForm) -> View {
    let state = studio.data.sheet;
    let change = move |f: &dyn Fn(&mut SheetForm)| {
        state.update(|form| {
            if let Some(form) = form {
                f(form);
            }
        });
    };
    let take_text = move |text: &str| {
        let read = text_or_file(text);
        change(&|form| {
            form.typed = text.into();
            form.error = read.as_ref().err().cloned();
            form.text = read.clone().unwrap_or_default();
            form.titled = None;
        });
    };
    let typed = text_area(form.typed.clone())
        .key("csv")
        .label("Rows as text")
        .placeholder("Choose a file, or paste the rows of a spreadsheet here")
        .rows(6)
        .on_change(take_text);
    let file = choose_file(
        studio,
        Pick::File("Tables", &["csv", "tsv", "txt"]),
        take_text,
    );
    let sheet = form.sheet();
    let rows = sheet.rows(&sheet.fields());
    let mut parts = vec![
        strong("Rows from a file").into(),
        align_start(file),
        typed.into(),
    ];
    if let Some(error) = &form.error {
        parts.push(problem_text(error).into());
    }
    if !sheet.cells.is_empty() {
        parts.push(named(
            "First line",
            kept(
                300.0,
                choices(
                    "First line",
                    &[(true, "Names of the columns"), (false, "Already a row")],
                    sheet.titled,
                    move |titled| change(&|form| form.titled = Some(titled)),
                ),
            ),
        ));
        if !rows_of(source).is_empty() {
            parts.push(named(
                "Rows of now",
                kept(
                    300.0,
                    choices(
                        "Rows of now",
                        &[(false, "Keep them"), (true, "Replace them")],
                        form.replace,
                        move |replace| change(&|form| form.replace = replace),
                    ),
                ),
            ));
        }
        parts.push(super::grid::table_of(&rows, &sheet.fields(), "Preview"));
        if sheet.left_out > 0 {
            parts.push(
                problem_text(format!(
                    "Only the first {MOST_ROWS} rows are taken. Example rows are part of the \
                     project; put larger lists in a table or a database.",
                ))
                .into(),
            );
        }
    }
    let (take, back) = (studio.clone(), studio.clone());
    let name = source.name.clone();
    parts.push(
        row([
            View::from(
                push("Take these rows", !rows.is_empty()).on_press(move |_| take.take_form(&name)),
            ),
            push("Back", true)
                .on_press(move |_| back.data.sheet.set(None))
                .into(),
        ])
        .spacing(6.0)
        .into(),
    );
    column(parts).spacing(6.0).cross(CrossAlign::Stretch).into()
}

impl SheetForm {
    pub fn sheet(&self) -> Sheet {
        let mut sheet = Sheet::read(&self.text);
        if let Some(titled) = self.titled {
            sheet.titled = titled;
        }
        sheet
    }
}

/// The fields with their kinds.
fn fields(studio: &Studio, source: &DataSource) -> View {
    let name = source.name.clone();
    let is_table = matches!(source.kind, SourceKind::Table(_));
    let help = match &source.kind {
        SourceKind::Table(_) => {
            "What is kept for every row. The table gives each row a number by itself."
        }
        SourceKind::Sample(_) => "What every row has.",
        _ => {
            "What is known about the rows. It is found by itself when you try a request or \
              choose a table; correct it here."
        }
    };
    let mut lines: Vec<View> = Vec::new();
    lines.push(
        row([
            wide(170.0, small("Name")),
            wide(170.0, small("Title for people")),
            wide(110.0, small("Kind")),
            wide(76.0, small("Required")),
        ])
        .spacing(8.0)
        .into(),
    );
    let count = source.fields.len();
    for (i, field) in source.fields.iter().enumerate() {
        lines.push(field_line(studio, source, i, field, count, is_table));
    }
    let (s, own) = (studio.clone(), name.clone());
    let mut parts = vec![part("Fields", help, lines)];
    parts.push(
        row([View::from(push("Add a field", true).on_press(move |_| {
            let done = s.change_source(&own, None, |source| {
                let taken: Vec<String> = source.known_fields();
                let name =
                    studio_model::names::free_name("field", &|n| taken.iter().any(|t| t == n));
                source.fields.push(Field::new(name, "", VariableKind::Text));
            });
            s.tell(done);
        }))])
        .into(),
    );
    if !is_table {
        parts.push(gap(0.0, 12.0));
        let mut options: Vec<String> = source.known_fields();
        options.retain(|f| !f.is_empty());
        let (s, own) = (studio.clone(), name);
        let chosen = source.key_field.clone();
        let shown = if chosen.is_empty() {
            faint("None: rows can only be shown").size(13.0)
        } else {
            body(&chosen)
        };
        let button = popup_button(
            studio,
            "Field that tells rows apart",
            shown,
            &chosen,
            move || options.iter().map(|f| item(f, f).into()).collect(),
            move |field: &str| {
                let field = field.to_string();
                let done = s.change_source(&own, None, |source| source.key_field = field);
                s.tell(done);
            },
        );
        parts.push(part(
            "The field that tells rows apart",
            "Usually a number that every row has only once. Changing and deleting a row need it.",
            vec![kept(260.0, button)],
        ));
    }
    stretched(parts)
}

fn field_line(
    studio: &Studio,
    source: &DataSource,
    i: usize,
    field: &Field,
    count: usize,
    is_table: bool,
) -> View {
    let name = source.name.clone();
    let named_field = {
        let (s, own) = (studio.clone(), name.clone());
        let key = format!("field name {i}");
        let is_database = matches!(source.kind, SourceKind::Database(_));
        bound_input(
            studio,
            &key.clone(),
            &format!("Name of field {}", i + 1),
            field.name.clone(),
            "",
            move |to| {
                let to = to.trim().to_string();
                if to.is_empty() {
                    return Err("A field needs a name.".into());
                }
                if is_table && !is_table_name(&to) {
                    return Err("Use small letters, digits and _, starting with a letter.".into());
                }
                let taken = s.peek(|p| {
                    let source = p.source(&own)?;
                    let mut others = source.fields.iter().enumerate();
                    Some(
                        others.any(|(at, f)| at != i && f.name == to)
                            || (is_table && to == source.key_field),
                    )
                });
                if taken.flatten() == Some(true) {
                    return Err("There is a field with this name already.".into());
                }
                s.change_source(&own, Some(&key), |source| {
                    let old = std::mem::replace(&mut source.fields[i].name, to.clone());
                    // The rows of a server keep the names the server gave them.
                    if !is_database {
                        for row in rows_mut(source) {
                            if let Some(value) = row.remove(&old) {
                                row.insert(to.clone(), value);
                            }
                        }
                    }
                    if source.key_field == old {
                        source.key_field.clone_from(&to);
                    }
                })
            },
        )
    };
    let title = {
        let (s, own) = (studio.clone(), name.clone());
        let key = format!("field title {i}");
        bound_input(
            studio,
            &key.clone(),
            &format!("Title of field {}", i + 1),
            field.title.clone(),
            &field.name,
            move |to| {
                s.change_source(&own, Some(&key), |source| {
                    source.fields[i].title = to.into();
                })
            },
        )
    };
    let kind = {
        let (s, own) = (studio.clone(), name.clone());
        popup_button(
            studio,
            &format!("Kind of field {}", i + 1),
            body(field.kind.title()),
            field.kind.title(),
            || {
                VariableKind::ALL
                    .iter()
                    .map(|k| item(k.title(), k.title()).into())
                    .collect()
            },
            move |title: &str| {
                let Some(kind) = VariableKind::ALL.into_iter().find(|k| k.title() == title) else {
                    return;
                };
                let done = s.change_source(&own, None, |source| {
                    source.fields[i].kind = kind;
                    let field = source.fields[i].name.clone();
                    for row in rows_mut(source) {
                        if let Some(value) = row.get_mut(&field) {
                            *value = super::sheet::cell_value(kind, &value.to_text());
                        }
                    }
                });
                s.tell(done);
            },
        )
    };
    let required = {
        let (s, own) = (studio.clone(), name.clone());
        small_switch(
            &format!("Field {} has to be filled in", i + 1),
            field.required,
            move |on| {
                let done = s.change_source(&own, None, |source| source.fields[i].required = on);
                s.tell(done);
            },
        )
    };
    let swap = |down: bool| {
        let (s, own) = (studio.clone(), name.clone());
        let (icon, words, on) = if down {
            (IconName::ChevronDown, "later", i + 1 < count)
        } else {
            (IconName::ChevronUp, "sooner", i > 0)
        };
        icon_tool(
            small_icon(icon).size_raw(12.0),
            &format!("Put field {} {words}", i + 1),
            on,
        )
        .on_press(move |_| {
            let to = if down { i + 1 } else { i.saturating_sub(1) };
            let done = s.change_source(&own, None, |source| source.fields.swap(i, to));
            s.tell(done);
        })
        .into()
    };
    let remove = {
        let (s, own) = (studio.clone(), name.clone());
        icon_tool(
            small_icon(IconName::Minus).size_raw(12.0),
            &format!("Remove field {}", field.name),
            true,
        )
        .on_press(move |_| {
            let done = s.change_source(&own, None, |source| {
                let gone = source.fields.remove(i);
                if gone.name != source.key_field {
                    for row in rows_mut(source) {
                        row.remove(&gone.name);
                    }
                }
            });
            s.tell(done);
        })
        .into()
    };
    row([
        wide(170.0, named_field),
        wide(170.0, title),
        wide(110.0, kind),
        wide(76.0, required),
        swap(false),
        swap(true),
        remove,
    ])
    .spacing(8.0)
    .cross(CrossAlign::Start)
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_is_read_and_a_text_is_not() {
        assert_eq!(text_or_file("name,city\na,b").unwrap(), "name,city\na,b");
        for place in ["/no/such.csv", r"Q:\no\such.csv", r"\\server\no\such.csv"] {
            assert!(text_or_file(place).is_err(), "{place}");
        }
        let file = std::env::temp_dir().join(format!("studio-sheet-{}.csv", std::process::id()));
        std::fs::write(&file, "name\nAna").unwrap();
        let place = format!("\"{}\"", file.display());
        assert_eq!(text_or_file(&place).unwrap(), "name\nAna");
        std::fs::write(&file, b"name\nJos\xe9").unwrap();
        assert_eq!(
            text_or_file(&file.display().to_string()).unwrap(),
            "name\nJosé"
        );
        std::fs::remove_file(&file).unwrap();
    }
}
