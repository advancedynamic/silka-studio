//! The history below the page, and the dialog with one earlier version.

use silka::core::view::{pad, tagged};
use silka::prelude::*;
use silka::widgets::menu::{item, separator};

use super::merge::{Conflict, Keep};
use super::repo::{History, Overview, Version};
use super::{Changes, Shown};
use crate::area::area;
use crate::kit::*;
use crate::sketch::miniature;
use crate::studio::Studio;

/// What a list of changes says before the rest is counted.
const LINES: usize = 5;

/// The panel. A component of its own, so it can keep state.
pub fn history(cx: &BuildCtx) -> View {
    let studio: Studio = cx.expect_env();
    studio.folder.get();
    if studio.history.read_for.get() != Some(studio.session.get()) {
        studio.read_history();
    }
    let found = studio.history.history.get();
    match &*found {
        History::Loading => nothing("Reading the history…", ""),
        History::NoGit => nothing(
            "The history needs the program Git",
            "Git keeps every version of a project, so that you can always go back. Install it \
             from git-scm.com and start the Studio again. Everything else works without it.",
        ),
        History::Failed(why) => nothing("The history cannot be read", why),
        History::None(_) => first(&studio),
        History::Kept(overview) => kept(cx, &studio, overview),
    }
}

/// A small text that may take more than one line.
fn words(text: impl Into<String>) -> View {
    pad(edges(4.0, 0.0, 4.0, 0.0), small(text).size(12.0)).into()
}

fn first(studio: &Studio) -> View {
    let mut parts = vec![
        words(
            "A version is the whole project as it is at one moment, with a note. You can look at \
             every version later and go back to it. They are kept in the folder of the project.",
        ),
        save_row(studio, "First version"),
    ];
    parts.extend(error_line(studio));
    pad(
        edges(4.0, EDGE, 8.0, EDGE),
        column([
            View::from(strong("Keep versions of this project")),
            stretched(parts),
        ])
        .spacing(2.0)
        .cross(CrossAlign::Stretch),
    )
    .into()
}

/// The note for the next version and the button that saves it. The name is
/// asked for once, when nobody knows it.
fn save_row(studio: &Studio, hint: &str) -> View {
    let busy = studio.history.busy.get().is_some();
    let (typing, enter, save) = (studio.clone(), studio.clone(), studio.clone());
    let note = tagged(
        "version note",
        input(studio.history.note.get(), "What did you change?")
            .placeholder(hint)
            .on_change(move |text| typing.history.note.set(text.to_string()))
            .on_submit(move |_| enter.save_version()),
    );
    let button = push("Save a version", !busy).on_press(move |_| save.save_version());
    let mut parts = vec![row([View::from(expanded(note)), button.into()])
        .spacing(6.0)
        .cross(CrossAlign::Center)
        .into()];
    let typed = studio.settings.with(|s| s.person.name.clone());
    // Until there is a version with it, so that it does not go while it is
    // being typed. Later it is changed under "Sharing".
    let used = studio.history.history.with(|history| match &**history {
        History::Kept(overview) => overview.versions.iter().any(|v| v.who == typed),
        _ => false,
    });
    let asked = !typed.is_empty() || studio.version_person().name.trim().is_empty();
    if asked && !used {
        let s = studio.clone();
        let name = tagged(
            "version person",
            input(typed, "Your name")
                .placeholder("Shown to others next to the version")
                .on_change(move |text| {
                    let name = text.to_string();
                    s.change_settings(|s| s.person.name = name);
                }),
        );
        parts.push(pad(edges(5.0, 0.0, 0.0, 0.0), named("Your name", name)).into());
    }
    stretched(parts)
}

fn error_line(studio: &Studio) -> Option<View> {
    let (text, details) = studio.history.error.get()?;
    let close = studio.clone();
    let mut said = vec![View::from(problem_text(text).size(12.0))];
    if !details.is_empty() {
        said.push(small(details).into());
    }
    Some(
        pad(
            edges(2.0, 0.0, 4.0, 0.0),
            row([
                View::from(expanded(stretched(said))),
                icon_tool(small_icon(IconName::Close), "Close this message", true)
                    .on_press(move |_| close.history.error.set(None))
                    .into(),
            ])
            .spacing(6.0)
            .cross(CrossAlign::Start),
        )
        .into(),
    )
}

fn kept(cx: &BuildCtx, studio: &Studio, overview: &Overview) -> View {
    let mut parts = vec![pad(edges(0.0, EDGE, 6.0, EDGE), tools(studio, overview)).into()];
    if let Some(error) = error_line(studio) {
        parts.push(pad(edges(0.0, EDGE, 0.0, EDGE), error).into());
    }
    parts.push(
        expanded(if studio.history.open.with(Option::is_some) {
            component("conflicts", conflicts)
        } else {
            match studio.history.shown.get() {
                Shown::Versions => versions(cx, studio, overview),
                Shown::Activity => component("activity", activity),
                Shown::Sharing => component("sharing", sharing),
            }
        })
        .into(),
    );
    stretched(parts)
}

fn tools(studio: &Studio, overview: &Overview) -> View {
    let turn = studio.clone();
    let shown = studio.history.shown.get();
    let mut parts = vec![wide(
        250.0,
        choices(
            "What the history shows",
            &[
                (Shown::Versions, "Versions"),
                (Shown::Activity, "Activity"),
                (Shown::Sharing, "Sharing"),
            ],
            shown,
            move |shown| {
                turn.history.shown.set_if_changed(shown);
            },
        ),
    )];
    let busy = studio.history.busy.get();
    let state = busy.map_or_else(|| state_of(overview), str::to_string);
    parts.push(cut(faint(state)));
    if busy.is_some() {
        let stop = studio.clone();
        parts.push(
            push("Stop", true)
                .on_press(move |_| stop.stop_sharing())
                .into(),
        );
    } else if overview.remote.is_some() && overview.blocked.is_none() {
        let count = |word: &str, n: usize| match n {
            0 => word.to_string(),
            n => format!("{word} ({n})"),
        };
        let (get, send) = (studio.clone(), studio.clone());
        parts.push(
            push(&count("Get", overview.to_get), true)
                .on_press(move |_| get.get_versions())
                .into(),
        );
        parts.push(
            push(&count("Send", overview.to_send), overview.to_send > 0)
                .on_press(move |_| send.send_versions())
                .into(),
        );
    }
    row(parts).spacing(6.0).cross(CrossAlign::Center).into()
}

fn state_of(overview: &Overview) -> String {
    if overview.blocked.is_some() {
        "Only to look at".into()
    } else if overview.changed {
        "There are changes that are not in a version yet".into()
    } else {
        "Everything that is saved is in the last version".into()
    }
}

fn versions(_: &BuildCtx, studio: &Studio, overview: &Overview) -> View {
    let t = active_theme();
    let chosen = studio.history.chosen.get();
    let rows = overview.versions.iter().map(|v| {
        let is = chosen.as_ref() == Some(&v.id);
        let (pick, open, own) = (studio.clone(), studio.clone(), v.clone());
        let id = v.id.clone();
        let inside = line(
            ROW,
            8.0,
            [
                gap(0.0, 0.0),
                cut(body(&v.what)),
                faint(&v.who).into(),
                wide(92.0, faint(&v.when)),
            ],
        );
        let row = area(&v.what, inside)
            .value(format!("{}, {}", v.who, v.when))
            .selected(is)
            .on_press(move |_| pick.choose_version(&id))
            .on_context(move |press| {
                let (studio, own) = (open.clone(), own.clone());
                studio.clone().popup_at(
                    press.at,
                    vec![
                        item("look", "Look at this version…").into(),
                        separator(),
                        item("back", "Go back to this version").into(),
                    ],
                    move |id| match id {
                        "look" => studio.look_at_version(&own),
                        _ => studio.go_back_to(&own),
                    },
                );
            });
        let on = chosen_color(&t);
        let row = if is { row.colors(on, on, on) } else { row };
        View::from(pad(edges(0.0, 4.0, 0.0, 4.0), row).key(v.id.as_str()))
    });
    let mut left = Vec::new();
    match &overview.blocked {
        Some(why) => left.push(pad(edges(0.0, EDGE, 4.0, EDGE), words(why)).into()),
        None => left.push(
            pad(
                edges(0.0, 8.0, 6.0, EDGE),
                save_row(studio, "What did you change?"),
            )
            .into(),
        ),
    }
    if overview.versions.is_empty() {
        left.push(nothing(
            "No versions yet",
            "Save the first one with a short note.",
        ));
    }
    left.push(
        expanded(scroll_view(pad(edges(0.0, 0.0, 8.0, 0.0), stretched(rows))).focusable(false))
            .into(),
    );
    let version = chosen.and_then(|id| overview.versions.iter().find(|v| v.id == id));
    row([
        View::from(expanded(stretched(left))),
        stack([gap(1.0, 0.0)]).background(line_color(&t)).into(),
        expanded(match version {
            Some(version) => details(studio, version),
            None => nothing(
                "Choose a version",
                "What changed in it is listed here, in words.",
            ),
        })
        .into(),
    ])
    .cross(CrossAlign::Stretch)
    .into()
}

fn details(studio: &Studio, version: &Version) -> View {
    let (look, back, a, b) = (
        studio.clone(),
        studio.clone(),
        version.clone(),
        version.clone(),
    );
    let free = studio.history.busy.get().is_none();
    let changes = studio
        .history
        .changes
        .with(|all| all.get(&version.id).cloned());
    stretched([
        pad(
            edges(0.0, EDGE, 4.0, EDGE),
            row([
                cut(faint(format!("{}, {}", version.who, version.date))),
                push("Look at it…", free)
                    .on_press(move |_| look.look_at_version(&a))
                    .into(),
                push("Go back to it", free)
                    .on_press(move |_| back.go_back_to(&b))
                    .into(),
            ])
            .spacing(6.0)
            .cross(CrossAlign::Center),
        )
        .into(),
        expanded(scroll_view(pad(
            edges(0.0, EDGE, 8.0, EDGE),
            stretched([
                strong(&version.what).into(),
                list_of(changes.as_deref(), usize::MAX),
            ]),
        )))
        .into(),
    ])
}

/// The changes by the part of the project they are in.
fn list_of(changes: Option<&Changes>, most: usize) -> View {
    let found = match changes {
        None => return words("Comparing…"),
        Some(Err(why)) => return words(why),
        Some(Ok(found)) if found.is_empty() => {
            return words("Nothing in the project itself changed.")
        }
        Some(Ok(found)) => found,
    };
    let mut parts = Vec::new();
    let (mut left, mut hidden) = (most, 0);
    for change in found {
        if left > 0 {
            parts.push(
                pad(
                    edges(6.0, 0.0, 1.0, 0.0),
                    small(&change.place).font_semibold(),
                )
                .into(),
            );
        }
        for what in &change.what {
            if left == 0 {
                hidden += 1;
                continue;
            }
            left -= 1;
            parts.push(
                pad(
                    edges(1.0, 0.0, 1.0, 10.0),
                    text(what.clone()).size(12.0).text_color(ColorToken::Label),
                )
                .into(),
            );
        }
    }
    if hidden > 0 {
        parts.push(
            pad(
                edges(1.0, 0.0, 1.0, 10.0),
                small(format!("and {hidden} more")),
            )
            .into(),
        );
    }
    stretched(parts)
}

// ---------------------------------------------------------------------------
// Who changed what
// ---------------------------------------------------------------------------

fn activity(cx: &BuildCtx) -> View {
    let studio: Studio = cx.expect_env();
    let found = studio.history.history.get();
    let History::Kept(overview) = &*found else {
        return gap(0.0, 0.0);
    };
    studio.explain_newest();
    let changes = studio.history.changes.get();
    let only = studio.history.only.get();
    let mut people: Vec<_> = overview.versions.iter().map(|v| v.who.clone()).collect();
    people.sort();
    people.dedup();
    let pick = studio.clone();
    let (listed, now) = (people.clone(), only.clone());
    let shown = only.clone().unwrap_or_else(|| "Everybody".into());
    let who = popup_button(
        &studio,
        "Whose changes",
        body(&shown),
        &shown,
        move || {
            std::iter::once(item("", "Everybody").radio(now.is_none()).into())
                .chain(listed.iter().map(|name| {
                    item(format!("+{name}"), name.as_str())
                        .radio(now.as_ref() == Some(name))
                        .into()
                }))
                .collect()
        },
        move |id| {
            let name = id.strip_prefix('+').map(str::to_string);
            pick.history.only.set_if_changed(name);
        },
    );
    let rows = overview
        .versions
        .iter()
        .filter(|v| only.as_ref().is_none_or(|name| *name == v.who))
        .map(|v| {
            let (open, own) = (studio.clone(), v.clone());
            let inside = row([
                wide(
                    150.0,
                    stretched([body(&v.who).into(), small(&v.when).into()]),
                ),
                expanded(stretched([
                    strong(&v.what).into(),
                    match changes.get(&v.id) {
                        Some(changes) => list_of(Some(changes), LINES),
                        // Further back than anybody reads at once.
                        None => gap(0.0, 0.0),
                    },
                ]))
                .into(),
            ])
            .spacing(8.0)
            .cross(CrossAlign::Start)
            .padding(edges(5.0, 8.0, 7.0, 8.0));
            View::from(
                pad(
                    edges(0.0, 4.0, 0.0, 4.0),
                    area(format!("{}: {}", v.who, v.what), inside).on_press(move |_| {
                        open.history.shown.set_if_changed(Shown::Versions);
                        open.choose_version(&own.id);
                    }),
                )
                .key(v.id.as_str()),
            )
        });
    stretched([
        pad(
            edges(0.0, EDGE, 4.0, EDGE),
            row([wide(180.0, who)]).cross(CrossAlign::Center),
        )
        .into(),
        expanded(scroll_view(pad(edges(0.0, 0.0, 8.0, 0.0), stretched(rows))).focusable(false))
            .into(),
    ])
}

// ---------------------------------------------------------------------------
// With others
// ---------------------------------------------------------------------------

fn sharing(cx: &BuildCtx) -> View {
    let studio: Studio = cx.expect_env();
    let found = studio.history.history.get();
    let History::Kept(overview) = &*found else {
        return gap(0.0, 0.0);
    };
    if let Some(why) = &overview.blocked {
        return pad(edges(0.0, EDGE, 0.0, EDGE), words(why)).into();
    }
    let saved = overview
        .remote
        .as_ref()
        .map(|r| r.address.clone())
        .unwrap_or_default();
    let typed = studio.history.address.get();
    let changed = typed.as_ref().is_some_and(|t| *t != saved);
    let shown = typed.unwrap_or_else(|| saved.clone());
    let (typing, enter, connect) = (studio.clone(), studio.clone(), studio.clone());
    let free = studio.history.busy.get().is_none();
    let field = row([
        View::from(expanded(
            input(shown, "Address of the shared project")
                .placeholder("https://… or a shared folder")
                .on_change(move |text| typing.history.address.set(Some(text.to_string())))
                .on_submit(move |_| enter.connect_sharing()),
        )),
        push("Connect", free && changed)
            .on_press(move |_| connect.connect_sharing())
            .into(),
    ])
    .spacing(6.0)
    .cross(CrossAlign::Center);
    let s = studio.clone();
    let person = studio.settings.with(|s| s.person.clone());
    let known = studio.version_person();
    let t = studio.clone();
    let form = stretched([
        words(
            "Others can work on the same project. Make an empty project at a service such as \
             GitHub or GitLab, or choose a folder all of you can open, and put its address here. \
             “Send” gives the others your versions; “Get” brings theirs. Nothing is sent before \
             you say so.",
        ),
        named("Address", field),
        gap(0.0, 5.0),
        named(
            "Your name",
            input(person.name, "Your name")
                .placeholder(known.name)
                .on_change(move |text| {
                    let name = text.to_string();
                    s.change_settings(|s| s.person.name = name);
                }),
        ),
        gap(0.0, 5.0),
        named(
            "Your email",
            input(person.email, "Your email")
                .placeholder(if known.email.is_empty() {
                    "Can stay empty".into()
                } else {
                    known.email
                })
                .on_change(move |text| {
                    let email = text.to_string();
                    t.change_settings(|s| s.person.email = email);
                }),
        ),
        words("Everybody who gets the project sees the name and the email of each version."),
    ]);
    scroll_view(pad(
        edges(0.0, EDGE, 8.0, EDGE),
        constrained(BoxConstraints::new(0.0, 620.0, 0.0, f32::INFINITY), form),
    ))
    .focusable(false)
    .into()
}

fn conflicts(cx: &BuildCtx) -> View {
    let studio: Studio = cx.expect_env();
    let Some(open) = studio.history.open.get() else {
        return gap(0.0, 0.0);
    };
    let answers = studio.history.answers.get();
    let left = open
        .conflicts
        .iter()
        .filter(|c| !answers.contains_key(&c.key))
        .count();
    let (stop, done) = (studio.clone(), studio.clone());
    let hint = match left {
        0 => "Everything is decided.".to_string(),
        1 => "1 left to decide".into(),
        n => format!("{n} left to decide"),
    };
    let cards = open
        .conflicts
        .iter()
        .map(|c| conflict(&studio, c, answers.get(&c.key).copied()));
    stretched([
        pad(
            edges(0.0, EDGE, 0.0, EDGE),
            words(
                "You and somebody else changed the same parts. Choose for each of them whose work \
                 to keep. The other one stays in the history, and what only one of you changed is \
                 taken over either way.",
            ),
        )
        .into(),
        expanded(scroll_view(pad(edges(2.0, EDGE, 8.0, EDGE), stretched(cards))).focusable(false))
            .into(),
        pad(
            edges(6.0, EDGE, 8.0, EDGE),
            row([
                cut(faint(hint)),
                push("Not now", true)
                    .on_press(move |_| stop.stop_getting())
                    .into(),
                push("Put together", left == 0)
                    .on_press(move |_| done.finish_getting())
                    .into(),
            ])
            .spacing(6.0)
            .cross(CrossAlign::Center),
        )
        .into(),
    ])
}

fn conflict(studio: &Studio, conflict: &Conflict, answer: Option<Keep>) -> View {
    let t = active_theme();
    let (pick, key) = (studio.clone(), conflict.key.clone());
    let side = |title: &str, what: &[String], keep: Keep| {
        let faded = answer.is_some_and(|a| a != keep);
        let mut lines = vec![small(title).font_semibold().into()];
        let ink = if faded { pale_ink(&t) } else { t.color.label };
        lines.extend(
            what.iter()
                .take(LINES)
                .map(|w| View::from(text(w.clone()).size(12.0).text_color_raw(ink))),
        );
        if what.len() > LINES {
            lines.push(small(format!("and {} more", what.len() - LINES)).into());
        }
        View::from(expanded(
            column(lines).spacing(2.0).cross(CrossAlign::Stretch),
        ))
    };
    let label = format!("Whose {} to keep", conflict.title);
    let inside = column([
        View::from(
            row([
                cut(strong(&conflict.title)),
                wide(
                    170.0,
                    choices(
                        &label,
                        &[(Some(Keep::Mine), "Mine"), (Some(Keep::Theirs), "Theirs")],
                        answer,
                        move |keep| {
                            if let Some(keep) = keep {
                                pick.answer_conflict(&key, keep);
                            }
                        },
                    ),
                ),
            ])
            .spacing(8.0)
            .cross(CrossAlign::Center),
        ),
        row([
            side("You", &conflict.mine, Keep::Mine),
            side("The others", &conflict.theirs, Keep::Theirs),
        ])
        .spacing(12.0)
        .cross(CrossAlign::Start)
        .into(),
    ])
    .spacing(5.0)
    .cross(CrossAlign::Stretch)
    .padding(edges(7.0, 10.0, 9.0, 10.0));
    pad(
        edges(0.0, 0.0, 6.0, 0.0),
        stack([crate::area::filled(inside)])
            .border(1.0, line_color(&t))
            .corners(t.corners(6.0)),
    )
    .key(conflict.key.as_str())
    .into()
}

// ---------------------------------------------------------------------------
// The dialog
// ---------------------------------------------------------------------------

/// One earlier version: a page as it was, and what changed in it.
pub fn earlier(cx: &BuildCtx) -> View {
    let studio: Studio = cx.expect_env();
    let Some(open) = studio.history.earlier.get() else {
        return gap(0.0, 0.0);
    };
    let version = &open.version;
    // The picture draws the start page, so the page that is shown becomes that.
    let mut project = open.snapshot.project.clone();
    project.start_page.clone_from(&open.page);
    let picture = pad(
        edges(0.0, 0.0, 0.0, 0.0),
        framed(miniature(&project, 380.0, 270.0)),
    )
    .key(format!("{} {}", version.id, open.page));
    let pages: Vec<_> = project
        .pages
        .iter()
        .map(|p| (p.id.clone(), p.name.clone()))
        .collect();
    let name = project
        .page(&open.page)
        .map(|p| p.name.clone())
        .unwrap_or_default();
    let (now, turn, own) = (open.page.clone(), studio.clone(), open.clone());
    let page = popup_button(
        &studio,
        "Page of the version",
        body(&name),
        &name,
        move || {
            pages
                .iter()
                .map(|(id, name)| item(id.as_str(), name.as_str()).radio(*id == now).into())
                .collect()
        },
        move |id| {
            let mut next = (*own).clone();
            next.page = id.to_string();
            turn.history.earlier.set(Some(std::rc::Rc::new(next)));
        },
    );
    let free = studio.history.busy.get().is_none();
    let (run, back) = (studio.clone(), studio.clone());
    let (a, b) = (open.clone(), version.clone());
    let changes = studio
        .history
        .changes
        .with(|all| all.get(&version.id).cloned());
    column([
        View::from(
            row([
                cut(strong(&version.what)),
                faint(format!("{}, {}", version.who, version.date)).into(),
            ])
            .spacing(8.0)
            .cross(CrossAlign::Center),
        ),
        row([
            wide(
                380.0,
                column([View::from(page), picture.into()])
                    .spacing(6.0)
                    .cross(CrossAlign::Stretch),
            ),
            expanded(sized(
                f32::INFINITY,
                300.0,
                scroll_view(list_of(changes.as_deref(), usize::MAX)),
            ))
            .into(),
        ])
        .spacing(12.0)
        .cross(CrossAlign::Start)
        .into(),
        row([
            cut(faint("Your project stays as it is until you go back.")),
            push("Try it out", free)
                .on_press(move |_| run.try_version(&a))
                .into(),
            push("Go back to this version", free)
                .on_press(move |_| back.go_back_to(&b))
                .into(),
        ])
        .spacing(6.0)
        .cross(CrossAlign::Center)
        .into(),
    ])
    .spacing(10.0)
    .cross(CrossAlign::Stretch)
    .into()
}

fn framed(view: View) -> View {
    stack([view])
        .border(1.0, line_color(&active_theme()))
        .clip()
        .into()
}
