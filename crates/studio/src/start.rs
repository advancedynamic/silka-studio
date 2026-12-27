//! What is shown while no project is open.

use silka::core::view::{pad, tagged};
use silka::platform::WindowButtonsInset;
use silka::prelude::*;
use silka::widgets::menu::item;
use studio_model::templates::{Template, TEMPLATES};

use crate::area::area;
use crate::assistant::main_push;
use crate::files::{short_path, Next};
use crate::icons::{tool_icon, Tool};
use crate::kit::*;
use crate::settings::Recent;
use crate::shell::BAR;
use crate::sketch::miniature;
use crate::studio::Studio;

const SIDE: f32 = 288.0;
const CARD: f32 = 208.0;

pub fn start(cx: &BuildCtx) -> View {
    let studio: Studio = cx.expect_env();
    let t = active_theme();
    let buttons = cx.env::<WindowButtonsInset>().unwrap_or_default().0;
    let recent = studio.settings.with(|s| s.recent.clone());

    let open = studio.clone();
    let mut side = vec![
        // Room for the buttons of the window.
        gap(buttons.max(0.0), BAR - 6.0),
        pad(
            edges(0.0, EDGE, 0.0, EDGE),
            line(28.0, 0.0, [View::from(expanded(strong("Recent projects")))]),
        )
        .into(),
    ];
    let list: Vec<View> = if recent.is_empty() {
        vec![nothing(
            "No projects yet",
            "Choose a template to make your first one.",
        )]
    } else {
        recent.iter().map(|r| recent_row(&studio, r)).collect()
    };
    side.push(expanded(scroll_view(stretched(list)).focusable(false)).into());
    side.push(divider().color_raw(line_color(&t)).into());
    side.push(
        pad(
            edges(10.0, EDGE, 12.0, EDGE),
            push("Open a project…", true).on_press(move |_| open.ask_open()),
        )
        .into(),
    );

    let cards = TEMPLATES.iter().enumerate().map(|(i, template)| {
        let card = template_card(&studio, template);
        if i == 0 {
            tagged("start", card)
        } else {
            card
        }
    });
    let main = column([
        constrained(
            BoxConstraints::new(0.0, 880.0, 0.0, f32::INFINITY),
            component("describe", describe),
        )
        .into(),
        gap(0.0, 22.0),
        View::from(
            text("Or begin with a template")
                .size(22.0)
                .font_semibold()
                .text_color(ColorToken::Label),
        ),
        faint("Choose what it begins with. Everything can be changed later.")
            .size(13.0)
            .into(),
        gap(0.0, 14.0),
        row(cards).wrap().gap(16.0, 16.0).into(),
    ])
    .spacing(4.0)
    .cross(CrossAlign::Stretch)
    .padding(edges(BAR + 16.0, 32.0, 32.0, 32.0));
    row([
        wide(
            SIDE,
            stack([stretched(side)])
                .expand()
                .background(panel_color(&t)),
        ),
        divider().vertical().color_raw(line_color(&t)).into(),
        expanded(
            stack([View::from(scroll_view(main).focusable(false))])
                .expand()
                .background(t.color.surface),
        )
        .into(),
    ])
    .cross(CrossAlign::Stretch)
    .into()
}

/// What the user can press to see how a description can look.
const EXAMPLES: [(&str, &str); 4] = [
    (
        "Suppliers",
        "I want to keep a list of my suppliers with their phone number, city and notes. I want to \
         search it and add new ones with a form.",
    ),
    (
        "Invoices",
        "An application for invoices: customers, invoices with a number, a date, an amount, the \
         tax and a total that is worked out, and whether they are paid. The start page shows how \
         much is still open.",
    ),
    (
        "Stock",
        "Keep track of the products in our store room: how many there are, what one costs and what \
         they are worth together. Show which ones are running low.",
    ),
    (
        "Feedback",
        "Visitors fill in a form with their name, how they liked it from 1 to 5, and a comment. I \
         see all answers and the average on a second page.",
    ),
];

/// The way to begin without a template.
fn describe(cx: &BuildCtx) -> View {
    let studio: Studio = cx.expect_env();
    let words = studio.assistant.description.get();
    let (typing, send, press) = (studio.clone(), studio.clone(), studio.clone());
    let examples = EXAMPLES.map(|(title, text)| {
        let fill = studio.clone();
        push(title, true)
            .on_press(move |_| fill.assistant.description.set(text.into()))
            .into()
    });
    let mut last: Vec<View> = vec![small("For example").into()];
    last.extend(examples);
    last.push(expanded(gap(0.0, 0.0)).into());
    last.push(
        main_push("Create it", !words.trim().is_empty())
            .on_press(move |_| press.describe(&press.assistant.description.peek()))
            .into(),
    );
    column([
        View::from(
            text("Describe your application")
                .size(22.0)
                .font_semibold()
                .text_color(ColorToken::Label),
        ),
        faint("The assistant builds a first version that you can change in every detail.")
            .size(13.0)
            .into(),
        gap(0.0, 6.0),
        text_area(words)
            .key("description")
            .label("Describe your application")
            .placeholder(
                "What is it for, what do you want to write down, and what do you want to see?",
            )
            .placeholder_color_raw(pale_ink(&active_theme()))
            .rows(3)
            .padding(silka::paint::Insets::symmetric(10.0, 7.0))
            .corners(active_theme().corners(6.0))
            .on_change(move |text| typing.assistant.description.set(text.to_string()))
            .on_submit(move |text| send.describe(text))
            .into(),
        gap(0.0, 2.0),
        row(last).spacing(6.0).cross(CrossAlign::Center).into(),
    ])
    .spacing(4.0)
    .cross(CrossAlign::Stretch)
    .into()
}

fn recent_row(studio: &Studio, recent: &Recent) -> View {
    let there = recent.folder.is_dir();
    let ink = if there {
        active_theme().color.label
    } else {
        pale_ink(&active_theme())
    };
    let place = if there {
        let parent = recent.folder.parent().unwrap_or(&recent.folder);
        short_path(parent)
    } else {
        "Moved or removed".into()
    };
    let inside = row([
        View::from(tool_icon(Tool::Folder).color_raw(soft_ink(&active_theme()))),
        expanded(
            column([
                View::from(body(&recent.name).text_color_raw(ink)),
                small(&place).single_line().into(),
            ])
            .spacing(1.0)
            .cross(CrossAlign::Stretch),
        )
        .into(),
    ])
    .spacing(9.0)
    .cross(CrossAlign::Center)
    .padding(edges(0.0, 8.0, 0.0, 8.0));
    let (open, menu) = (studio.clone(), studio.clone());
    let (folder, own) = (recent.folder.clone(), recent.folder.clone());
    let shown = area(&recent.name, high(40.0, inside))
        .value(&place)
        .on_press(move |_| open.leave(Next::Open(folder.clone())))
        .on_context(move |press| {
            let (studio, folder) = (menu.clone(), own.clone());
            let entries = vec![item("forget", "Remove from this list").into()];
            menu.popup_at(press.at, entries, move |_| {
                studio.change_settings(|s| s.forget(&folder));
            });
        });
    pad(edges(0.0, 4.0, 0.0, 4.0), shown)
        .key(recent.folder.display().to_string())
        .into()
}

fn template_card(studio: &Studio, template: &'static Template) -> View {
    let t = active_theme();
    let preview = stack([pad(
        silka::paint::Insets::all(1.0),
        miniature(&template.project(template.title), CARD - 2.0, 130.0),
    )])
    .border(1.0, line_color(&t));
    let words = column([
        View::from(strong(template.title)),
        small(template.summary).max_lines(2).into(),
    ])
    .spacing(2.0)
    .cross(CrossAlign::Stretch)
    .padding(edges(0.0, 2.0, 0.0, 2.0));
    let inside = column([View::from(preview), high(50.0, words)])
        .spacing(8.0)
        .cross(CrossAlign::Stretch)
        .padding(silka::paint::Insets::all(8.0));
    let make = studio.clone();
    wide(
        CARD + 16.0,
        area(template.title, inside)
            .value(template.summary)
            .radius(8.0)
            .on_press(move |_| make.ask_new(template.key)),
    )
}
