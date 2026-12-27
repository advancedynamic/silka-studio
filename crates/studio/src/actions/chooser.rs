//! The list of actions to add: searched by typing, in groups by what they are
//! for.

use silka::core::access::AccessRole;
use silka::core::input::{KeyCode, KeyEvent, NamedKey};
use silka::core::view::{pad, tagged};
use silka::prelude::*;
use silka::widgets::scroll_view::use_scroll_handle;
use silka::widgets::text_field::ArrowKeys;
use studio_model::action::MAX_ACTION_DEPTH;
use studio_model::Step;

use super::cards::At;
use super::{fields, Path};
use crate::area::area;
use crate::formula_field::{boxed, listen};
use crate::kit::*;

/// The search field, for the keyboard.
pub(super) const TAG: &str = "action search";

/// Every action in its group, with what it does.
const GROUPS: &[(&str, &[(&str, &str)])] = &[
    (
        "Pages and messages",
        &[
            ("Go to a page", "Shows another page of the application."),
            ("Go back", "Shows the page that was open before."),
            (
                "Show a message",
                "A few words in the corner that go away by themselves.",
            ),
            ("Open a dialog", "Shows a dialog of this page."),
            ("Close the dialog", "Closes a dialog again."),
            ("Open a link", "Opens a website or the mail program."),
        ],
    ),
    (
        "Inputs",
        &[
            (
                "Check the inputs",
                "Marks what is missing or wrong. The actions after it only happen when \
                 everything is right.",
            ),
            ("Clear the inputs", "Forgets what was typed."),
        ],
    ),
    (
        "Data",
        &[
            ("Add a record", "Puts a new row in a list of your data."),
            ("Change a record", "Writes new values in a row."),
            ("Delete a record", "Removes a row for good."),
            (
                "Select a record",
                "Makes a row the chosen one, so that others can show it.",
            ),
            ("Load data again", "Gets the newest rows."),
            (
                "Run a request or query",
                "Asks a web service or a database for something.",
            ),
        ],
    ),
    (
        "Decisions and variables",
        &[
            ("Only if", "Does something only when a condition is true."),
            (
                "Ask for confirmation",
                "Asks a question first, for example before deleting.",
            ),
            ("Set a variable", "Remembers something for later."),
        ],
    ),
    (
        "Files and signing in",
        &[
            ("Save a file", "Asks where, and writes a text or a table."),
            ("Sign in", "Signs somebody in with what they typed."),
            ("Sign out", "Forgets who is using the application."),
        ],
    ),
    (
        "The application",
        &[(
            "Change the language",
            "Shows it in another of its languages.",
        )],
    ),
];

struct Choice {
    group: &'static str,
    title: &'static str,
    help: &'static str,
    step: Step,
}

/// What fits the words, in the order of the groups. An action the model has and
/// this list does not is still offered, at the end.
fn found(search: &str, can_nest: bool) -> Vec<Choice> {
    let words = search.trim().to_lowercase();
    let mut steps = Step::choices();
    let mut all: Vec<Choice> = Vec::new();
    for (group, entries) in GROUPS {
        for (title, help) in *entries {
            if let Some(at) = steps.iter().position(|(own, _)| own == title) {
                all.push(Choice {
                    group,
                    title,
                    help,
                    step: steps.remove(at).1,
                });
            }
        }
    }
    all.extend(steps.into_iter().map(|(title, step)| Choice {
        group: "More",
        title,
        help: "",
        step,
    }));
    all.retain(|one| can_nest || one.step.lists().is_empty());
    if words.is_empty() {
        return all;
    }
    let fits = |text: &str| {
        let text = text.to_lowercase();
        words.split_whitespace().all(|word| text.contains(word))
    };
    // A name that fits says more than a word in the explanation.
    all.retain(|one| fits(&format!("{} {} {}", one.title, one.group, one.help)));
    all.sort_by_key(|one| !fits(one.title));
    all
}

const LINE: f32 = 22.0;
const TITLE: f32 = 21.0;

/// A component of its own, because the list remembers how far it is scrolled
/// and is not always there.
pub(super) fn chooser(at: &At, path: &Path) -> View {
    let (at, path) = (at.clone(), path.clone());
    component("chooser", move |_| view(&at, &path))
}

fn view(at: &At, path: &Path) -> View {
    let t = active_theme();
    let state = &at.studio.actions;
    let (adding, search) = (state.adding, state.search);
    let words = search.get();
    let choices = found(&words, path.len() / 2 + 1 < MAX_ACTION_DEPTH);
    let marked = adding
        .with(|a| a.as_ref().map(|a| a.2))
        .unwrap_or_default()
        .min(choices.len().saturating_sub(1));
    let mark = move |line: usize| {
        adding.update(|a| {
            if let Some(a) = a {
                a.2 = line;
            }
        });
    };

    let mut rows: Vec<View> = Vec::new();
    let (mut group, mut height, mut from) = ("", 0.0, 0.0);
    for (i, choice) in choices.iter().enumerate() {
        if group != choice.group && words.trim().is_empty() {
            group = choice.group;
            height += TITLE;
            rows.push(high(
                TITLE,
                pad(edges(6.0, 8.0, 0.0, 8.0), small(group).font_semibold()),
            ));
        }
        if i == marked {
            from = height;
        }
        height += LINE;
        let fill = if i == marked {
            chosen_color(&t)
        } else {
            invisible()
        };
        let (own, path, step) = (at.clone(), path.clone(), choice.step.clone());
        rows.push(
            area(
                choice.title,
                high(
                    LINE,
                    pad(
                        edges(0.0, 8.0, 0.0, 8.0),
                        align_start(body(choice.title).size(12.0)),
                    ),
                ),
            )
            .role(AccessRole::MenuItem)
            .selected(i == marked)
            .radius(0.0)
            .colors(fill, t.color.surface_hover, t.color.surface_hover)
            .on_press(move |_| own.add(&path, vec![fields::filled(&own, step.clone()).into()]))
            .into(),
        );
    }
    let count = choices.len();
    let mut parts = Vec::new();
    let submit = {
        let (own, path) = (at.clone(), path.clone());
        let step = choices.get(marked).map(|choice| choice.step.clone());
        move |_: &str| {
            if let Some(step) = &step {
                own.add(&path, vec![fields::filled(&own, step.clone()).into()]);
            }
        }
    };
    parts.push(
        pad(
            edges(4.0, 4.0, 4.0, 4.0),
            tagged(
                TAG,
                input(words.clone(), "Search the actions")
                    .key("action search")
                    .placeholder("Search")
                    .arrow_keys(ArrowKeys::Bubble)
                    .leading(
                        small_icon(IconName::Search)
                            .size_raw(12.0)
                            .color_raw(pale_ink(&t)),
                    )
                    .on_change(move |text| {
                        search.set(text.to_string());
                        mark(0);
                    })
                    .on_submit(submit),
            ),
        )
        .into(),
    );
    parts.push(divider().color_raw(line_color(&t)).into());
    if rows.is_empty() {
        parts.push(
            pad(
                edges(8.0, 8.0, 8.0, 8.0),
                small("No action has these words."),
            )
            .into(),
        );
    } else {
        let room = height.min(300.0);
        let scroll = use_scroll_handle();
        let (top, seen) = (scroll.offset(), scroll.extent());
        if seen > 0.0 && (from < top || from + LINE > top + seen) {
            scroll.jump_to((from - room / 2.0).max(0.0));
        }
        parts.push(high(
            room,
            scroll_view(stretched(rows))
                .handle(&scroll)
                .focusable(false),
        ));
    }
    if let Some(choice) = choices.get(marked).filter(|c| !c.help.is_empty()) {
        parts.push(divider().color_raw(line_color(&t)).into());
        parts.push(pad(edges(4.0, 8.0, 5.0, 8.0), small(choice.help)).into());
    }
    listen(boxed(stretched(parts)), move |key: &KeyEvent| {
        match &key.code {
            KeyCode::Named(NamedKey::ArrowDown) if count > 0 => mark((marked + 1) % count),
            KeyCode::Named(NamedKey::ArrowUp) if count > 0 => mark((marked + count - 1) % count),
            KeyCode::Named(NamedKey::Escape) => adding.set(None),
            _ => return false,
        }
        true
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_action_is_in_the_list_with_an_explanation() {
        let all = found("", true);
        assert_eq!(all.len(), Step::choices().len());
        assert!(all.iter().all(|one| !one.help.is_empty()));
        assert!(all.iter().all(|one| one.group != "More"));
        assert!(found("", false).iter().all(|o| o.step.lists().is_empty()));
    }

    #[test]
    fn a_search_finds_names_before_explanations() {
        assert_eq!(found("message", true)[0].title, "Show a message");
        assert_eq!(found("mail", true)[0].title, "Open a link");
        assert_eq!(found("delete", true)[0].title, "Delete a record");
        assert!(found("zzz", true).is_empty());
    }
}
