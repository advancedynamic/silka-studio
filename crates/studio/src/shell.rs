//! The window: the toolbar, the three areas around the page, and the status
//! bar.

use silka::core::access::AccessRole;
use silka::core::view::{pad, tagged};
use silka::core::MainAlign;
use silka::paint::Insets;
use silka::platform::{ThemeControl, WindowButtonsInset};
use silka::prelude::*;
use silka::widgets::command_palette::{command, PaletteStyle};
use silka::widgets::menu::{item, separator, MenuEntry};
use silka::widgets::overlay::{Anchor, Side};
use silka::widgets::{command_palette, toasts};
use studio_model::check::Severity;

use crate::area::{area, filled, splitter};
use crate::assistant::{help_with_problems, page_or_proposal, panel};
use crate::commands;
use crate::data::data;
use crate::dialogs;
use crate::git::history;
use crate::host::with_keys;
use crate::icons::Tool;
use crate::inspector::inspector;
use crate::kit::*;
use crate::layers::layers;
use crate::pages::pages;
use crate::palette::palette;
use crate::problems::problems;
use crate::settings::{Look, Settings};
use crate::start::start;
use crate::studio::{BottomTab, Device, LeftTab, Studio};

/// The height of the bar at the top, which is also the title bar.
pub const BAR: f32 = 40.0;
const STATUS: f32 = 24.0;

impl Studio {
    pub fn toggle_look(&self) {
        let dark = self.settings.peek_with(|s| s.look) == Look::Dark;
        self.change_settings(|s| s.look = if dark { Look::Light } else { Look::Dark });
    }
}

/// The whole application.
pub fn view(cx: &BuildCtx) -> View {
    let studio: Studio = cx.expect_env();
    let _ = studio.tasks.set(cx.tasks());
    let wanted = match studio.settings.with(|s| s.look) {
        Look::System => None,
        Look::Light => Some(Appearance::Light),
        Look::Dark => Some(Appearance::Dark),
    };
    let control = ThemeControl::of(cx);
    if control.choice().appearance != wanted {
        control.set_appearance(wanted);
    }
    let content = if studio.is_open() {
        component("workspace", workspace)
    } else {
        component("start screen", start)
    };
    let mut layer = overlay_layer(drag_layer(&studio.drag, content));
    if let Some(dialog) = dialogs::overlays(cx) {
        layer = layer.overlay(dialog);
    }
    if let Some((words, rect)) = studio.tip.get() {
        layer = layer.overlay(
            tooltip(words)
                .key("tip")
                .anchor(Anchor::Rect(rect))
                .side(Side::Bottom)
                .open(true),
        );
    }
    let mut commands_style = PaletteStyle::from_theme(&active_theme());
    commands_style.row_height = 28.0;
    commands_style.title_size = 13.0;
    commands_style.max_visible = 12;
    commands_style.shortcut = pale_ink(&active_theme());
    commands_style.section = soft_ink(&active_theme());
    commands_style.disabled = pale_ink(&active_theme());
    let run = studio.clone();
    let close = studio.clone();
    layer = layer
        .overlays(studio.popup_overlays())
        .overlay(
            command_palette(commands::all().map(|c| {
                let mut entry = command(c.id, c.label(&studio))
                    .section(c.section.title())
                    .enabled(c.is_enabled(&studio));
                if let Some(keys) = c.menu_shortcut() {
                    entry = entry.shortcut(keys);
                }
                entry
            }))
            .style(commands_style)
            .label("Commands")
            .placeholder("Type what you want to do")
            .empty_message("There is no command like that.")
            .bind(studio.palette)
            .on_run(move |id| {
                run.palette.set_open(false);
                run.run(id);
            })
            .key("commands")
            .overlay(),
        )
        .overlay(toasts(studio.toasts.items()).on_dismiss(move |id| {
            close.toasts.dismiss(id);
        }));
    with_keys(&studio, layer)
}

/// Changes one size of the window and keeps it within its limits.
fn drag_size(studio: &Studio, change: impl Fn(&mut Settings, f32) + 'static) -> impl Fn(f32) {
    let studio = studio.clone();
    move |by| {
        studio.change_settings(|s| {
            change(s, by);
            *s = std::mem::take(s).sound();
        });
    }
}

fn workspace(cx: &BuildCtx) -> View {
    let studio: Studio = cx.expect_env();
    let t = active_theme();
    let sizes = studio.settings.get();
    let panel = |view: View| View::from(stack([view]).expand().background(panel_color(&t)));

    let mut middle = Vec::new();
    if sizes.left {
        middle.push(wide(sizes.left_width, panel(component("left", left))));
        middle.push(edge(
            &t,
            splitter(
                "Width of the left side",
                true,
                drag_size(&studio, |s, by| s.left_width += by),
            ),
        ));
    }
    let mut centre = vec![View::from(expanded(component(
        "page or proposal",
        page_or_proposal,
    )))];
    if sizes.bottom {
        centre.push(edge(
            &t,
            splitter(
                "Height of the lower side",
                false,
                drag_size(&studio, |s, by| s.bottom_height -= by),
            ),
        ));
        centre.push(high(
            sizes.bottom_height,
            panel(component("bottom", bottom)),
        ));
    }
    middle.push(expanded(stretched(centre)).into());
    if sizes.right {
        middle.push(edge(
            &t,
            splitter(
                "Width of the right side",
                true,
                drag_size(&studio, |s, by| s.right_width -= by),
            ),
        ));
        middle.push(wide(sizes.right_width, panel(component("right", right))));
    }
    let rule = || View::from(divider().color_raw(line_color(&t)));
    stretched([
        tagged("toolbar", component("toolbar", toolbar)),
        rule(),
        expanded(row(middle).cross(CrossAlign::Stretch)).into(),
        rule(),
        component("status", status),
    ])
}

/// The colour of the panels behind a splitter, so that it reads as their edge.
fn edge(t: &Theme, splitter: View) -> View {
    stack([splitter]).background(panel_color(t)).into()
}

fn left(cx: &BuildCtx) -> View {
    let studio: Studio = cx.expect_env();
    let tab = studio.left_tab.get();
    let turn = studio.clone();
    let body = match tab {
        LeftTab::Components => component("components", palette),
        LeftTab::Layers => component("layers", layers),
        LeftTab::Pages => component("pages", pages),
    };
    stretched([
        pad(
            edges(8.0, EDGE, 0.0, EDGE),
            choices(
                "Left side",
                &[
                    (LeftTab::Components, "Components"),
                    (LeftTab::Layers, "Layers"),
                    (LeftTab::Pages, "Pages"),
                ],
                tab,
                move |tab| {
                    turn.left_tab.set_if_changed(tab);
                    turn.renaming.set_if_changed(None);
                },
            ),
        )
        .into(),
        expanded(body).into(),
    ])
}

/// The inspector or the assistant.
fn right(cx: &BuildCtx) -> View {
    let studio: Studio = cx.expect_env();
    let t = active_theme();
    let assistant = studio.sees_assistant();
    let tab = |title: &str, is: bool| {
        let ink = if is { t.color.label } else { soft_ink(&t) };
        let under = if is { t.color.accent } else { invisible() };
        let words = body(title).size(12.0).text_color_raw(ink);
        let turn = studio.clone();
        let inside = stretched([
            high(26.0, center(pad(Insets::symmetric(8.0, 0.0), words))),
            stack([gap(0.0, 2.0)]).background(under).into(),
        ]);
        let to_assistant = title == "Assistant";
        area(title, inside)
            .role(AccessRole::Tab)
            .selected(is)
            .radius(0.0)
            .on_press(move |_| {
                if to_assistant {
                    turn.open_assistant();
                } else {
                    turn.assistant.open.set_if_changed(None);
                }
            })
    };
    let tabs = row([
        View::from(tab("Selection", !assistant)),
        tab("Assistant", assistant).into(),
    ])
    .main(MainAlign::Start)
    .padding(edges(2.0, 4.0, 0.0, 4.0));
    stretched([
        stack([filled(tabs)])
            .label("Right side of the window")
            .role(AccessRole::TabList)
            .into(),
        divider().color_raw(line_color(&t)).into(),
        expanded(if assistant {
            component("assistant", panel)
        } else {
            component("inspector", inspector)
        })
        .into(),
    ])
}

/// The area below the page.
fn bottom(cx: &BuildCtx) -> View {
    let studio: Studio = cx.expect_env();
    let tab = studio.bottom_tab.get();
    let found = studio.found.with(|f| f.len());
    let (turn, close) = (studio.clone(), studio.clone());
    let content = match tab {
        BottomTab::Problems => component("problems", problems),
        BottomTab::Preview => component("run log", crate::preview::run_log),
        BottomTab::Data => component("data", data),
        BottomTab::History => component("history", history),
    };
    let named = if found == 0 {
        "Problems".to_string()
    } else {
        format!("Problems ({found})")
    };
    let tabs = choices(
        "Lower side",
        &[
            (BottomTab::Problems, named.as_str()),
            (BottomTab::Preview, "Preview"),
            (BottomTab::Data, "Data"),
            (BottomTab::History, "History"),
        ],
        tab,
        move |tab| {
            turn.bottom_tab.set_if_changed(tab);
        },
    );
    stretched([
        pad(
            edges(5.0, 6.0, 5.0, EDGE),
            row([
                wide(370.0, tabs),
                expanded(gap(0.0, 0.0)).into(),
                help_with_problems(&studio).unwrap_or_else(|| gap(0.0, 0.0)),
                gap(6.0, 0.0),
                icon_tool(small_icon(IconName::Close), "Close the lower side", true)
                    .on_press(move |_| close.change_settings(|s| s.bottom = false))
                    .into(),
            ])
            .cross(CrossAlign::Center),
        )
        .into(),
        expanded(tagged("bottom", content)).into(),
    ])
}

/// A button on the bar with a word, for the commands everything is about.
fn bar_word(studio: &Studio, id: &'static str, title: &str) -> View {
    let Some(command) = commands::find(id) else {
        return gap(0.0, 0.0);
    };
    let run = studio.clone();
    push(title, command.is_enabled(studio))
        .on_press(move |_| {
            run.run(id);
        })
        .into()
}

/// A button on the bar for a command.
fn bar_tool(studio: &Studio, picture: Tool, id: &'static str, on: Option<bool>) -> View {
    let Some(command) = commands::find(id) else {
        return gap(0.0, 0.0);
    };
    let run = studio.clone();
    let mut button = press_tool(picture, command.title, command.is_enabled(studio))
        .focusable(true)
        .on_press(move |_| {
            run.run(id);
        });
    if let Some(on) = on {
        button = button.toggled(on);
        if on {
            let t = active_theme();
            button = button.colors(
                t.color.surface_hover,
                t.color.surface_hover,
                t.color.surface_pressed,
            );
        }
    }
    let shortcut = command
        .menu_shortcut()
        .map(|s| format!("  {}", s.platform_text()))
        .unwrap_or_default();
    let label = command.label(studio);
    let (tip, words) = (studio.clone(), format!("{label}{shortcut}"));
    button
        .on_rest(move |rect| {
            tip.tip.set(rect.map(|rect| (words.clone(), rect)));
        })
        .into()
}

fn toolbar(cx: &BuildCtx) -> View {
    let studio: Studio = cx.expect_env();
    let t = active_theme();
    let buttons = cx.env::<WindowButtonsInset>().unwrap_or_default().0;
    let sizes = studio.settings.get();
    let name = studio.read(|p| p.name.clone()).unwrap_or_default();
    studio.selection.get();
    let page = studio.page.get();
    let page_name = studio.page_name(&page);
    let zoom = studio.zoom.get();
    let (device, fit) = (studio.device.get(), studio.fit.get());

    let mut start = Vec::new();
    if buttons <= 0.0 {
        // There is no menu bar above the window here.
        let menu = studio.clone();
        start.push(
            icon_tool(small_icon(IconName::Menu).size_raw(16.0), "Menu", true)
                .on_down()
                .on_press(move |press| {
                    let run = menu.clone();
                    menu.popup_under(press.rect, menu.main_menu(), move |id| {
                        run.run(id);
                    });
                })
                .into(),
        );
    }
    start.extend([
        bar_tool(&studio, Tool::Left, "view.left", Some(sizes.left)),
        gap(6.0, 0.0),
        bar_tool(&studio, Tool::Undo, "edit.undo", None),
        bar_tool(&studio, Tool::Redo, "edit.redo", None),
        bar_tool(&studio, Tool::Save, "file.save", None),
        gap(8.0, 0.0),
        cut(strong(name)),
    ]);

    let (open, listed) = (studio.clone(), studio.clone());
    let pages = popup_button(
        &studio,
        "Page",
        body(&page_name),
        &page_name,
        move || {
            let now = listed.page.peek();
            let mut entries: Vec<MenuEntry> = listed
                .peek(|p| {
                    p.pages
                        .iter()
                        .map(|x| {
                            item(x.id.as_str(), x.name.as_str())
                                .radio(x.id == now)
                                .into()
                        })
                        .collect()
                })
                .unwrap_or_default();
            entries.push(separator());
            entries.push(item("+", "New page").into());
            entries
        },
        move |id| {
            if id == "+" {
                open.add_page();
            } else {
                open.open_page(&id.to_string());
            }
        },
    );
    let size = studio.clone();
    let project = studio.clone();
    let devices = popup_button(
        &studio,
        "Size of the page",
        body(device.title()),
        device.title(),
        move || {
            Device::ALL
                .into_iter()
                .map(|d| {
                    let (w, h) = project.peek(|p| d.size(p)).unwrap_or_default();
                    item(d.title(), format!("{}  {w} × {h}", d.title()))
                        .radio(d == device)
                        .into()
                })
                .collect()
        },
        move |id| {
            if let Some(d) = Device::ALL.into_iter().find(|d| d.title() == id) {
                size.device.set_if_changed(d);
            }
        },
    );
    let zooming = studio.clone();
    let percent = format!("{}%", (zoom * 100.0).round());
    let zooms = popup_button(
        &studio,
        "Zoom",
        body(&percent),
        &percent,
        move || {
            let sizes = [50, 75, 100, 125, 150, 200].into_iter().map(|z| {
                let own = !fit && (zoom * 100.0).round() as i32 == z;
                item(z.to_string(), format!("{z}%")).radio(own).into()
            });
            [
                item("fit", "Fit in the window").radio(fit).into(),
                separator(),
            ]
            .into_iter()
            .chain(sizes)
            .collect()
        },
        move |id| {
            if id == "fit" {
                zooming.fit.set(true);
            } else if let Ok(z) = id.parse::<f32>() {
                zooming.set_zoom(z / 100.0);
            }
        },
    );
    let middle = line(
        BAR,
        6.0,
        [wide(150.0, pages), wide(136.0, devices), wide(76.0, zooms)],
    );
    let end = [
        View::from(expanded(gap(0.0, 0.0))),
        if studio.preview.running.get() {
            bar_word(&studio, "run.stop", "Stop")
        } else {
            bar_word(&studio, "run.preview", "Preview")
        },
        gap(4.0, 0.0),
        bar_word(&studio, "run.build", "Build"),
        gap(6.0, 0.0),
        bar_tool(&studio, Tool::Settings, "file.settings", None),
        bar_tool(&studio, Tool::Bottom, "view.bottom", Some(sizes.bottom)),
        bar_tool(&studio, Tool::Right, "view.right", Some(sizes.right)),
    ];
    let bar = row([
        View::from(expanded(line(BAR, 2.0, start))),
        middle,
        expanded(line(BAR, 2.0, end)).into(),
    ])
    .cross(CrossAlign::Center)
    .padding(edges(0.0, 8.0, 0.0, buttons.max(8.0)));
    stack([filled(high(BAR, bar))])
        .background(panel_color(&t))
        .label("Toolbar")
        .role(silka::core::access::AccessRole::Toolbar)
        .into()
}

fn status(cx: &BuildCtx) -> View {
    let studio: Studio = cx.expect_env();
    let t = active_theme();
    let found = studio.found.get();
    let errors = found
        .iter()
        .filter(|p| p.severity == Severity::Error)
        .count();
    let (tint, words) = match found.len() {
        0 => (ColorToken::Success, "No problems".to_string()),
        1 => (ColorToken::Warning, "1 problem".to_string()),
        n => (ColorToken::Warning, format!("{n} problems")),
    };
    let tint = if errors > 0 {
        ColorToken::Destructive
    } else {
        tint
    };
    let picture = if found.is_empty() {
        IconName::Check
    } else {
        IconName::Warning
    };
    let selection = studio.selection.get();
    let path = studio
        .read_page(|_, page| {
            let id = match selection.as_slice() {
                [id] => id,
                [] => return String::new(),
                many => return format!("{} components selected", many.len()),
            };
            page.root
                .path_to(id)
                .iter()
                .enumerate()
                .map(|(i, n)| {
                    if i == 0 {
                        page.name.clone()
                    } else {
                        crate::studio::node_title(n)
                    }
                })
                .collect::<Vec<_>>()
                .join(" › ")
        })
        .unwrap_or_default();
    let dirty = studio.is_dirty();
    let show = studio.clone();
    let count = area(
        &words,
        line(
            20.0,
            5.0,
            [
                gap(1.0, 0.0),
                small_icon(picture).size_raw(12.0).color(tint).into(),
                small(&words).into(),
                gap(3.0, 0.0),
            ],
        ),
    )
    .on_press(move |_| {
        show.run("view.problems");
    });
    let bar = row([
        View::from(count),
        expanded(
            row([View::from(small(path).single_line())])
                .main(MainAlign::Start)
                .padding(edges(0.0, 12.0, 0.0, 12.0)),
        )
        .into(),
        tagged(
            "save state",
            small(if dirty { "Not saved" } else { "Saved" }),
        ),
    ])
    .cross(CrossAlign::Center)
    .padding(edges(0.0, 12.0, 0.0, 6.0));
    stack([filled(high(STATUS, bar))])
        .background(panel_color(&t))
        .into()
}
