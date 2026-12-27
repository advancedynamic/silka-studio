//! The conversation, and the field to write in.

use silka::core::view::{pad, tagged};
use silka::paint::Insets;
use silka::prelude::*;
use silka::widgets::menu::item;

use super::keep::{Fate, Said, Who};
use super::setup::statement;
use super::{Wish, Working};
use crate::area::area;
use crate::icons::{tool_icon, Tool};
use crate::kit::*;
use crate::studio::{node_title, Studio};

/// To begin with, in a project that has something in it already.
const IDEAS: [&str; 4] = [
    "Add a page for customers with a form to add one",
    "Add a dashboard with totals and a chart",
    "Make the start page clearer",
    "What could this application still need?",
];

/// Changes that are listed before the rest is counted.
const LISTED: usize = 14;

pub(crate) fn panel(cx: &BuildCtx) -> View {
    let studio: Studio = cx.expect_env();
    column([
        component("assistant head", head),
        expanded(component("assistant talk", talk)).into(),
        divider().color_raw(line_color(&active_theme())).into(),
        component("assistant field", field),
    ])
    .cross(CrossAlign::Stretch)
    .key(studio.session.get().to_string())
    .into()
}

fn head(cx: &BuildCtx) -> View {
    let studio: Studio = cx.expect_env();
    let service = studio.assistant.service.get();
    let has_talk = studio.assistant.talk.with(|talk| !talk.is_empty());
    let words = if service.is_ready() {
        format!("{} · {}", service.model, service.place())
    } else {
        "No service chosen yet".into()
    };
    let menu = studio.clone();
    pad(
        edges(0.0, 6.0, 0.0, EDGE),
        line(
            28.0,
            4.0,
            [
                cut(small(words).single_line()),
                icon_tool(
                    tool_icon(Tool::Settings).size_raw(14.0),
                    "Settings of the assistant",
                    true,
                )
                .on_down()
                .on_press(move |press| {
                    let pick = menu.clone();
                    let entries = vec![
                        item("setup", "Choose the service…").into(),
                        item("sent", "Show what is sent…")
                            .enabled(service.is_ready())
                            .into(),
                        silka::widgets::menu::separator(),
                        item("forget", "Delete this conversation")
                            .enabled(has_talk)
                            .into(),
                    ];
                    menu.popup_under(press.rect, entries, move |id| match id {
                        "setup" => pick.set_up_assistant(),
                        "sent" => pick.open_panel("What is sent", 640.0, sent),
                        _ => pick.forget_talk(),
                    });
                })
                .into(),
            ],
        ),
    )
    .into()
}

/// Everything that goes out, word for word.
pub(super) fn sent(cx: &BuildCtx) -> View {
    let studio: Studio = cx.expect_env();
    let text = studio.what_is_sent().map(|request| request.to_text());
    let service = studio.assistant.service.get();
    column([
        statement(&service.address, service.examples),
        small("This is the text of the next question, word for word:").into(),
        text_area(text.unwrap_or_default())
            .key("sent")
            .label("What is sent")
            .read_only(true)
            .rows(18)
            .padding(Insets::symmetric(8.0, 6.0))
            .into(),
    ])
    .spacing(10.0)
    .cross(CrossAlign::Stretch)
    .into()
}

fn talk(cx: &BuildCtx) -> View {
    let studio: Studio = cx.expect_env();
    let own = &studio.assistant;
    let talk = own.talk.get();
    let working = own.working.get();
    let waiting = own.waiting.get();
    let ready = own.service.with(|service| service.is_ready());
    let mut parts: Vec<View> = Vec::new();
    if talk.is_empty() && working.is_none() && waiting.is_none() {
        parts.push(welcome(&studio, ready));
    }
    let last = talk.len().saturating_sub(1);
    for (i, said) in talk.iter().enumerate() {
        let is_last = i == last && working.is_none() && waiting.is_none();
        parts.push(
            column([entry(&studio, said, is_last)])
                .cross(CrossAlign::Stretch)
                .key(i)
                .into(),
        );
    }
    if let Some(working) = working {
        parts.push(progress(&working));
    }
    if let Some(wish) = waiting.filter(|_| ready) {
        parts.push(consent(&studio, &wish));
    }
    scroll_view(
        column(parts)
            .spacing(12.0)
            .cross(CrossAlign::Stretch)
            .padding(edges(8.0, EDGE, 14.0, EDGE)),
    )
    .handle(&own.down)
    .focusable(false)
    .into()
}

fn welcome(studio: &Studio, ready: bool) -> View {
    let mut parts = vec![
        View::from(strong("What should the application do?")),
        small(
            "Write it in your own words. You see every change on the page first, and nothing \
             stays until you accept it.",
        )
        .into(),
    ];
    if ready {
        for idea in IDEAS {
            let ask = studio.clone();
            parts.push(
                suggestion(idea)
                    .on_press(move |_| {
                        ask.assistant.words.set(idea.into());
                        ask.focus_on("ask");
                    })
                    .into(),
            );
        }
    } else {
        let set_up = studio.clone();
        parts.push(
            row([View::from(
                push("Choose a service…", true).on_press(move |_| set_up.set_up_assistant()),
            )])
            .into(),
        );
    }
    column(parts).spacing(6.0).cross(CrossAlign::Stretch).into()
}

/// Something to press that is a whole sentence.
pub(super) fn suggestion(words: &str) -> crate::area::Area {
    area(
        words,
        pad(
            Insets::symmetric(8.0, 5.0),
            text(words).size(12.0).text_color(ColorToken::Label),
        ),
    )
    .border(line_color(&active_theme()))
}

/// The first question to a service waits until the user has read this.
fn consent(studio: &Studio, wish: &Wish) -> View {
    let service = studio.assistant.service.get();
    let (agree, show, drop) = (studio.clone(), studio.clone(), studio.clone());
    column([
        bubble(&wish.text),
        card(vec![
            strong("Before the first question").into(),
            statement(&service.address, service.examples),
            row([View::from(push("Show everything", true).on_press(
                move |_| show.open_panel("What is sent", 640.0, sent),
            ))])
            .into(),
            row([
                View::from(push("Cancel", true).on_press(move |_| drop.drop_setup())),
                expanded(gap(0.0, 0.0)).into(),
                main_push("Send", true)
                    .on_press(move |_| agree.agree())
                    .into(),
            ])
            .into(),
        ]),
    ])
    .spacing(12.0)
    .cross(CrossAlign::Stretch)
    .into()
}

/// The button that goes on.
pub(crate) fn main_push(label: &str, enabled: bool) -> crate::area::Area {
    if !enabled {
        return push(label, false);
    }
    let t = active_theme();
    let words = row([View::from(
        body(label).font_semibold().text_color(ColorToken::OnAccent),
    )])
    .cross(CrossAlign::Center)
    .padding(Insets::symmetric(12.0, 0.0));
    area(label, high(FIELD, words)).colors(
        t.color.accent,
        t.color.accent_hover,
        t.color.accent_pressed,
    )
}

fn card(parts: Vec<View>) -> View {
    let t = active_theme();
    column(parts)
        .spacing(6.0)
        .cross(CrossAlign::Stretch)
        .padding(Insets::all(10.0))
        .background(t.color.surface)
        .corners(t.corners(7.0))
        .border(1.0, line_color(&t))
        .into()
}

/// What the user said.
fn bubble(words: &str) -> View {
    let t = active_theme();
    pad(
        edges(0.0, 0.0, 0.0, 20.0),
        column([View::from(
            text(words).size(13.0).text_color(ColorToken::Label),
        )])
        .cross(CrossAlign::Stretch)
        .padding(Insets::symmetric(10.0, 7.0))
        .background(chosen_color(&t))
        .corners(t.corners(8.0)),
    )
    .into()
}

fn entry(studio: &Studio, said: &Said, is_last: bool) -> View {
    let plain = |words: &str| View::from(text(words).size(13.0).text_color(ColorToken::Label));
    match said.who {
        Who::User => bubble(&said.text),
        Who::Trouble => {
            let mut parts = vec![View::from(small(&said.text).size(12.0))];
            if is_last {
                let (again, set_up) = (studio.clone(), studio.clone());
                let mut buttons = vec![View::from(
                    push("Try again", true).on_press(move |_| again.ask_again()),
                )];
                if said.settings {
                    buttons.push(
                        push("Settings…", true)
                            .on_press(move |_| set_up.set_up_assistant())
                            .into(),
                    );
                }
                parts.push(row(buttons).spacing(6.0).into());
            }
            column(parts).spacing(6.0).cross(CrossAlign::Stretch).into()
        }
        Who::Assistant => {
            let mut parts = vec![plain(&said.text)];
            if is_last {
                for choice in &said.choices {
                    let (ask, own) = (studio.clone(), choice.clone());
                    parts.push(
                        suggestion(choice)
                            .on_press(move |_| {
                                ask.ask_assistant(Wish {
                                    text: own.clone(),
                                    ..Wish::default()
                                });
                            })
                            .into(),
                    );
                }
            }
            if said.fate != Fate::Nothing {
                parts.push(changes(studio, said));
            }
            column(parts).spacing(8.0).cross(CrossAlign::Stretch).into()
        }
    }
}

/// One line of a list, with its sign in front.
fn listed(sign: View, words: &str) -> View {
    row([
        wide(14.0, pad(edges(1.0, 0.0, 0.0, 0.0), sign)),
        expanded(text(words).size(12.0).text_color(ColorToken::Label)).into(),
    ])
    .spacing(4.0)
    .cross(CrossAlign::Start)
    .into()
}

/// What a proposal does to the project, and what became of it.
fn changes(studio: &Studio, said: &Said) -> View {
    let warn = || {
        small_icon(IconName::Warning)
            .size_raw(12.0)
            .color(ColorToken::Warning)
            .into()
    };
    let head = match said.fate {
        Fate::Kept => "Accepted",
        Fate::Dropped => "Discarded",
        Fate::Replaced => "Changed further below",
        Fate::Open | Fate::Nothing => "What changes",
    };
    let mut parts = vec![View::from(strong(head).size(12.0))];
    if matches!(said.fate, Fate::Dropped | Fate::Replaced) {
        return card(parts);
    }
    for change in said.changes.iter().take(LISTED) {
        parts.push(listed(small("•").into(), change));
    }
    if said.changes.len() > LISTED {
        parts.push(small(format!("and {} more", said.changes.len() - LISTED)).into());
    }
    if !said.outside.is_empty() {
        parts.push(strong("Connects to the outside").size(12.0).into());
        parts.extend(said.outside.iter().map(|one| listed(warn(), one)));
    }
    if !said.problems.is_empty() && said.fate == Fate::Open {
        parts.push(strong("Still to do").size(12.0).into());
        parts.extend(said.problems.iter().map(|one| listed(warn(), one)));
    }
    if said.fate == Fate::Open {
        parts.push(decision(studio));
    }
    card(parts)
}

/// Accept or discard; the same in the conversation and above the page.
pub(super) fn decision(studio: &Studio) -> View {
    let idle = studio.assistant.working.with(Option::is_none);
    let (keep, drop) = (studio.clone(), studio.clone());
    row([
        View::from(push("Discard", idle).on_press(move |_| drop.discard())),
        main_push("Accept", idle)
            .on_press(move |_| keep.accept())
            .into(),
    ])
    .spacing(6.0)
    .into()
}

fn progress(working: &Working) -> View {
    let done = small_icon(IconName::Check)
        .size_raw(12.0)
        .color(ColorToken::Success);
    let mut parts: Vec<View> = working
        .done
        .iter()
        .map(|one| listed(done.clone().into(), one))
        .collect();
    if !working.text.trim().is_empty() {
        parts.push(
            text(working.text.trim())
                .size(13.0)
                .text_color(ColorToken::Label)
                .into(),
        );
    }
    parts.push(small(&working.now).size(12.0).into());
    column(parts).spacing(4.0).cross(CrossAlign::Stretch).into()
}

fn field(cx: &BuildCtx) -> View {
    let studio: Studio = cx.expect_env();
    let own = &studio.assistant;
    let words = own.words.get();
    let busy = own.working.with(Option::is_some);
    let open = own.shown.with(Option::is_some);
    let whole = own.whole.get();
    let selection = studio.selection.get();
    let about = match selection.as_slice() {
        [one] if !open => studio
            .read_page(|_, page| page.root.find(one).map(node_title))
            .flatten(),
        _ => None,
    };
    let mut parts = Vec::new();
    if let Some(name) = about {
        let turn = studio.clone();
        parts.push(
            row([
                small_switch(&format!("About {name}"), !whole, move |on| {
                    turn.assistant.whole.set(!on);
                }),
                cut(small(format!("About {name}")).single_line()),
            ])
            .spacing(6.0)
            .cross(CrossAlign::Center)
            .into(),
        );
    }
    let (typing, send) = (studio.clone(), studio.clone());
    let placeholder = if open {
        "Change this…"
    } else {
        "What should change?"
    };
    parts.push(tagged(
        "ask",
        text_area(words.clone())
            .key("ask")
            .label("Ask the assistant")
            .placeholder(placeholder)
            .placeholder_color_raw(pale_ink(&active_theme()))
            .auto_grow(3, 8)
            .padding(Insets::symmetric(8.0, 5.0))
            .corners(active_theme().corners(6.0))
            .on_change(move |text| typing.assistant.words.set(text.to_string()))
            .on_submit(move |_| send.ask_words()),
    ));
    let (send, stop) = (studio.clone(), studio.clone());
    let shortcut = if cfg!(target_os = "macos") {
        "⌘ Return sends"
    } else {
        "Ctrl+Enter sends"
    };
    parts.push(
        row([
            expanded(small(shortcut)).into(),
            if busy {
                View::from(push("Stop", true).on_press(move |_| stop.stop_asking()))
            } else {
                main_push("Send", !words.trim().is_empty())
                    .on_press(move |_| send.ask_words())
                    .into()
            },
        ])
        .cross(CrossAlign::Center)
        .into(),
    );
    column(parts)
        .spacing(6.0)
        .cross(CrossAlign::Stretch)
        .padding(edges(8.0, EDGE, 10.0, EDGE))
        .into()
}
