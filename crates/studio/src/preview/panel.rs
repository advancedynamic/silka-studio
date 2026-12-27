//! The list of what a preview did.

use silka::core::view::pad;
use silka::prelude::*;

use super::log::{Entry, Kind};
use crate::area::area;
use crate::kit::*;
use crate::studio::Studio;

/// The list, with what can be done about the preview above it. A component of
/// its own.
pub fn run_log(cx: &BuildCtx) -> View {
    let studio: Studio = cx.expect_env();
    let running = studio.preview.running.get();
    let behind = studio.preview.behind.get();
    let earlier = studio.preview.earlier.get();
    let entries = studio.preview.entries.get();
    let follow = studio.settings.with(|s| s.follow);

    let state = match (running, &earlier, behind) {
        (false, _, _) => "Not running".to_string(),
        (true, Some(title), _) => format!("Shows the version “{title}”"),
        (true, None, true) => "Your last changes are not in it yet".into(),
        (true, None, false) => "Shows the project as it is now".into(),
    };
    let mut tools = vec![cut(faint(state))];
    if running && (behind || earlier.is_some()) && !(follow && earlier.is_none()) {
        let s = studio.clone();
        tools.push(
            push("Show the changes", true)
                .on_press(move |_| s.refresh_preview())
                .into(),
        );
    }
    let (a, b, c) = (studio.clone(), studio.clone(), studio.clone());
    tools.push(
        pad(
            edges(0.0, 0.0, 0.0, 8.0),
            row([
                View::from(faint("Follow my changes")),
                wide(
                    30.0,
                    small_switch("Follow my changes", follow, move |on| {
                        a.change_settings(|s| s.follow = on);
                        if on && a.preview.behind.peek() {
                            a.plan_follow();
                        }
                    }),
                ),
            ])
            .spacing(8.0)
            .cross(CrossAlign::Center),
        )
        .into(),
    );
    tools.push(
        push("Clear", !entries.list.is_empty())
            .on_press(move |_| b.preview.entries.update(super::Entries::clear))
            .into(),
    );
    tools.push(if running {
        push("Stop", true)
            .on_press(move |_| c.stop_preview())
            .into()
    } else {
        push("Start", true)
            .on_press(move |_| c.start_preview())
            .into()
    });
    let list = if entries.list.is_empty() {
        nothing(
            "Nothing happened yet",
            "Start the preview and use the application. The pages it opens, what the buttons do, \
             the requests it makes and everything that goes wrong are listed here.",
        )
    } else {
        // The newest first: it is what somebody just did, and it needs no
        // scrolling.
        stretched(
            entries
                .list
                .iter()
                .rev()
                .map(|entry| line_of(&studio, entry)),
        )
    };
    stretched([
        pad(
            edges(0.0, EDGE, 4.0, EDGE),
            row(tools).spacing(6.0).cross(CrossAlign::Center),
        )
        .into(),
        expanded(
            scroll_view(pad(edges(0.0, 0.0, 8.0, 0.0), list)).focusable(entries.list.is_empty()),
        )
        .into(),
    ])
}

fn line_of(studio: &Studio, entry: &Entry) -> View {
    let ink = |words: silka::widgets::Text| {
        if entry.bad {
            words.text_color(ColorToken::Destructive)
        } else {
            words
        }
    };
    let words = if entry.kind == Kind::Error {
        // An error is read to the end.
        expanded(pad(
            edges(4.0, 0.0, 4.0, 0.0),
            text(entry.text.clone())
                .size(13.0)
                .text_color(ColorToken::Destructive),
        ))
        .into()
    } else {
        cut(ink(body(&entry.text)))
    };
    let inside = row([
        wide(40.0, faint(entry.time())),
        wide(64.0, ink(faint(entry.kind.title()))),
        words,
        ink(faint(&entry.detail)).into(),
    ])
    .spacing(8.0)
    .cross(CrossAlign::Center)
    .padding(edges(0.0, 8.0, 0.0, 8.0));
    let (s, page, node) = (studio.clone(), entry.page.clone(), entry.node.clone());
    // Something the project no longer has cannot be shown.
    let there = studio.peek(|p| p.page(&page).is_some()) == Some(true);
    let name = format!("{}: {}", entry.kind.title(), entry.text);
    View::from(
        pad(
            edges(0.0, 4.0, 0.0, 4.0),
            area(
                name,
                constrained(
                    BoxConstraints::new(0.0, f32::INFINITY, ROW, f32::INFINITY),
                    inside,
                ),
            )
            .value(&entry.detail)
            .enabled(there)
            .on_press(move |_| {
                let node = Some(&node).filter(|id| s.peek(|p| p.node(id).is_some()) == Some(true));
                s.go_to(Some(&page), node);
            }),
        )
        .key(entry.number as usize),
    )
}
