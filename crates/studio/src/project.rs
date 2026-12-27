//! The settings of the application as a whole.

use silka::core::view::{pad, tagged};
use silka::prelude::*;
use silka::widgets::menu::{item, separator};
use studio_model::document::{Appearance as Look, Navigation, Preset as Style, Project};
use studio_model::editor::{Edit, ProjectSettings};
use studio_model::style;

use crate::inspector::image_popup;
use crate::kit::*;
use crate::studio::Studio;

const WIDTH: f32 = 470.0;

/// The colours offered as the accent; any other can be typed.
const ACCENTS: [(&str, &str); 8] = [
    ("#007AFF", "Blue"),
    ("#5856D6", "Indigo"),
    ("#AF52DE", "Purple"),
    ("#FF2D55", "Pink"),
    ("#D70015", "Red"),
    ("#C93400", "Orange"),
    ("#248A3D", "Green"),
    ("#636366", "Gray"),
];

impl Studio {
    /// Changes the settings; `field` is the one being typed in, if any.
    pub fn change_project(
        &self,
        field: Option<&str>,
        change: impl FnOnce(&mut ProjectSettings),
    ) -> Result<(), String> {
        let Some(mut settings) = self.peek(ProjectSettings::of) else {
            return Ok(());
        };
        change(&mut settings);
        if field.is_none() {
            self.finish_typing();
        }
        let edit = Edit::UpdateProject {
            settings: Box::new(settings),
        };
        self.edit_typing(field.unwrap_or("project"), "Project settings", vec![edit])
    }
}

type Put = fn(&mut ProjectSettings, String);

pub fn settings(cx: &BuildCtx) -> View {
    let studio: Studio = cx.expect_env();
    let Some(project) = studio.read(Project::clone) else {
        return gap(0.0, 0.0);
    };
    let words =
        |key: &'static str, label: &str, saved: String, hint: &str, empty: bool, put: Put| {
            let s = studio.clone();
            bound_input(&studio, key, label, saved, hint, move |text| {
                if !empty && text.trim().is_empty() {
                    return Err("This cannot be empty.".into());
                }
                s.change_project(Some(key), |p| put(p, text.trim().to_string()))
            })
        };
    let number =
        |key: &'static str, label: &str, value: f64, put: fn(&mut ProjectSettings, f64)| {
            let s = studio.clone();
            let saved = studio_model::Value::Number(value).to_text();
            bound_input(&studio, key, label, saved, "", move |text| {
                match text.trim().parse::<f64>() {
                    Ok(n) if (100.0..=10_000.0).contains(&n) => {
                        s.change_project(Some(key), |p| put(p, n))
                    }
                    _ => Err("From 100 to 10000.".into()),
                }
            })
        };
    let pair = |a: View, b: View| {
        View::from(
            row([
                View::from(expanded(a)),
                sized(12.0, FIELD, center(faint("×"))),
                expanded(b).into(),
            ])
            .spacing(4.0)
            .cross(CrossAlign::Start),
        )
    };

    let s = studio.clone();
    let icon = image_popup(
        &studio,
        "Icon of the application",
        project.icon.as_deref().unwrap_or(""),
        false,
        move |path| {
            let path = path.map(str::to_string);
            drop(s.change_project(None, |p| p.icon = path));
        },
    );
    let general = section(
        &studio,
        "Application",
        vec![
            named(
                "Name",
                tagged(
                    "dialog",
                    words(
                        "project:name",
                        "Application name",
                        project.name.clone(),
                        "",
                        false,
                        |p, t| p.name = t,
                    ),
                ),
            ),
            named(
                "Identifier",
                words(
                    "project:id",
                    "Identifier",
                    project.id.clone(),
                    "com.company.application",
                    false,
                    |p, t| p.id = t,
                ),
            ),
            named(
                "Version",
                words(
                    "project:version",
                    "Version",
                    project.version.clone(),
                    "1.0.0",
                    false,
                    |p, t| {
                        p.version = t;
                    },
                ),
            ),
            named("Icon", icon),
            named("Publisher", publisher(&studio)),
            named(
                "Currency",
                words(
                    "project:currency",
                    "Currency",
                    project.currency.clone(),
                    "$",
                    true,
                    |p, t| {
                        p.currency = t;
                    },
                ),
            ),
        ],
    );

    let w = &project.window;
    let s = studio.clone();
    let window = section(
        &studio,
        "Window",
        vec![
            named(
                "Title",
                words(
                    "project:title",
                    "Window title",
                    w.title.clone().unwrap_or_default(),
                    "The name of the application",
                    true,
                    |p, t| p.window.title = Some(t).filter(|t| !t.is_empty()),
                ),
            ),
            named(
                "Opens at",
                pair(
                    number("project:width", "Window width", w.width, |p, n| {
                        p.window.width = n
                    }),
                    number("project:height", "Window height", w.height, |p, n| {
                        p.window.height = n
                    }),
                ),
            ),
            named(
                "Smallest",
                pair(
                    number(
                        "project:min_width",
                        "Smallest width",
                        w.min_width,
                        |p, n| {
                            p.window.min_width = n;
                        },
                    ),
                    number(
                        "project:min_height",
                        "Smallest height",
                        w.min_height,
                        |p, n| {
                            p.window.min_height = n;
                        },
                    ),
                ),
            ),
            named(
                "Resizable",
                small_switch("Resizable", w.resizable, move |on| {
                    drop(s.change_project(None, |p| p.window.resizable = on));
                }),
            ),
        ],
    );

    let (a, b, c) = (studio.clone(), studio.clone(), studio.clone());
    let theme = section(
        &studio,
        "Look",
        vec![
            named(
                "Style",
                choices(
                    "Style",
                    &[(Style::Cupertino, "Mac"), (Style::Tailwind, "Web")],
                    project.theme.preset,
                    move |preset| drop(a.change_project(None, |p| p.theme.preset = preset)),
                ),
            ),
            named(
                "Light or dark",
                choices(
                    "Light or dark",
                    &[
                        (Look::System, "As the computer"),
                        (Look::Light, "Light"),
                        (Look::Dark, "Dark"),
                    ],
                    project.theme.appearance,
                    move |look| drop(b.change_project(None, |p| p.theme.appearance = look)),
                ),
            ),
            named("Accent", accent(&studio, project.theme.accent.as_deref())),
        ],
    );
    let start = project.start_page.clone();
    let pages: Vec<_> = project
        .pages
        .iter()
        .map(|p| (p.id.clone(), p.name.clone()))
        .collect();
    let shown = studio.page_name(&start);
    let first = studio.clone();
    let navigation = section(
        &studio,
        "Navigation",
        vec![
            named(
                "Menu",
                choices(
                    "Menu",
                    &[
                        (Navigation::Sidebar, "At the side"),
                        (Navigation::Tabs, "Tabs"),
                        (Navigation::None, "None"),
                    ],
                    project.navigation,
                    move |navigation| {
                        drop(c.change_project(None, |p| p.navigation = navigation));
                    },
                ),
            ),
            named(
                "Start page",
                popup_button(
                    &studio,
                    "Start page of the application",
                    body(&shown),
                    &shown,
                    move || {
                        pages
                            .iter()
                            .map(|(id, name)| {
                                item(id.as_str(), name.as_str()).radio(*id == start).into()
                            })
                            .collect()
                    },
                    move |id| first.make_start_page(&id.to_string()),
                ),
            ),
        ],
    );
    let form = scroll_view(stretched([
        general,
        window,
        theme,
        navigation,
        component("roles", roles),
    ]))
    .focusable(false);
    sized(WIDTH, 440.0, form)
}

/// Who makes the application. Kept on this computer, next to the choices for
/// building, because the project itself has no place for it.
fn publisher(studio: &Studio) -> View {
    let folder = studio.folder.get().unwrap_or_default();
    let (of, typed) = studio.build.publisher.get();
    let shown = if of == folder {
        typed
    } else {
        studio.project_choices().publisher
    };
    let s = studio.clone();
    stretched([
        input(shown, "Publisher")
            .placeholder("Your name or your company")
            .on_change(move |text| {
                let mut choices = s.project_choices();
                choices.publisher = text.to_string();
                s.keep_choices(&choices);
                s.build.publisher.set((folder.clone(), text.to_string()));
            })
            .into(),
        pad(
            edges(2.0, 0.0, 3.0, 1.0),
            small("Shown by Windows and Linux as the maker. Remembered on this computer."),
        )
        .into(),
    ])
}

/// Which role may open which page.
fn roles(cx: &BuildCtx) -> View {
    let studio: Studio = cx.expect_env();
    let typed = studio.build.new_role;
    let pages = studio.read(|p| p.pages.clone()).unwrap_or_default();
    let signs_in = studio.read(|p| p.sign_in.is_some()).unwrap_or_default();
    let mut known: Vec<String> = pages.iter().flat_map(|p| p.roles.clone()).collect();
    let folder = studio.folder.get().unwrap_or_default();
    let (of, waiting) = studio.build.new_roles.get();
    if of == folder {
        known.extend(waiting);
    }
    known.sort();
    known.dedup();

    let mut rows = vec![small(if signs_in {
        "The service people sign in to says which roles somebody has. The names here have to be \
         the same as there, also in capitals."
    } else {
        "This needs signing in, which is set up under “Data”. Until then every page has to be \
         open to everybody."
    })
    .into()];
    let (s, add) = (studio.clone(), studio.clone());
    let new = typed.get();
    let role = new.trim().to_string();
    let fresh = !role.is_empty() && !known.contains(&role);
    let put = std::rc::Rc::new(move || {
        let role = typed.peek().trim().to_string();
        if !role.is_empty() {
            add.build.new_roles.update(|(of, all)| {
                if *of != folder {
                    of.clone_from(&folder);
                    all.clear();
                }
                if !all.contains(&role) {
                    all.push(role);
                }
            });
            typed.set(String::new());
        }
    });
    let enter = put.clone();
    rows.push(named(
        "New role",
        row([
            View::from(expanded(
                input(new, "New role")
                    .placeholder("Such as manager")
                    .on_change(move |text| typed.set(text.to_string()))
                    .on_submit(move |_| enter()),
            )),
            push("Add", fresh).on_press(move |_| put()).into(),
        ])
        .spacing(6.0)
        .cross(CrossAlign::Center),
    ));
    rows.extend(pages.iter().map(|page| {
        let shown = match (&page.roles[..], page.needs_sign_in) {
            ([], false) => "Everybody".to_string(),
            ([], true) => "Everybody who signed in".into(),
            (roles, _) => roles.join(", "),
        };
        let (own, all) = (page.clone(), known.clone());
        let (s, id) = (s.clone(), page.id.clone());
        let label = format!("Who may open {}", page.name);
        View::from(
            column([named(
                &page.name,
                popup_button(
                    &studio,
                    &label,
                    body(&shown),
                    &shown,
                    move || {
                        let nobody = own.roles.is_empty();
                        let mut items = vec![
                            item("everybody", "Everybody")
                                .radio(nobody && !own.needs_sign_in)
                                .into(),
                            item("signed in", "Everybody who signed in")
                                .radio(nobody && own.needs_sign_in)
                                .into(),
                        ];
                        if !all.is_empty() {
                            items.push(separator());
                        }
                        items.extend(all.iter().map(|role| {
                            item(format!("+{role}"), role.as_str())
                                .checkbox(own.roles.contains(role))
                                .into()
                        }));
                        items
                    },
                    move |choice| {
                        let choice = choice.to_string();
                        s.change_page(&id, |page| match choice.strip_prefix('+') {
                            Some(role) => {
                                let had = page.roles.len();
                                page.roles.retain(|own| own != role);
                                if page.roles.len() == had {
                                    page.roles.push(role.into());
                                }
                                page.needs_sign_in = true;
                            }
                            None => {
                                page.roles.clear();
                                page.needs_sign_in = choice == "signed in";
                            }
                        });
                    },
                ),
            )])
            .cross(CrossAlign::Stretch)
            .key(page.id.as_str()),
        )
    }));
    section(&studio, "Roles", rows)
}

fn accent(studio: &Studio, value: Option<&str>) -> View {
    let t = active_theme();
    let own = value.is_some_and(|v| !ACCENTS.iter().any(|(c, _)| c.eq_ignore_ascii_case(v)));
    let shown = match value {
        None => "Of the style".to_string(),
        Some(v) => ACCENTS
            .iter()
            .find(|(c, _)| c.eq_ignore_ascii_case(v))
            .map_or_else(|| "Own color".into(), |(_, title)| (*title).to_string()),
    };
    let color = value
        .and_then(style::parse_hex)
        .map_or(t.color.accent, silka::paint::Color::hexa);
    let dot = sized(
        14.0,
        14.0,
        stack(Vec::<View>::new())
            .background(color)
            .corners(t.corners(7.0)),
    );
    let (s, now) = (studio.clone(), value.map(str::to_string));
    let button = popup_button(
        studio,
        "Accent color",
        row([dot, body(&shown).into()])
            .spacing(6.0)
            .cross(CrossAlign::Center),
        &shown,
        move || {
            std::iter::once(item("", "Of the style").radio(now.is_none()).into())
                .chain(ACCENTS.iter().map(|(c, title)| {
                    let is = now.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(c));
                    item(*c, *title).radio(is).into()
                }))
                .chain([item("#3366CC", "Own color…").radio(own).into()])
                .collect()
        },
        move |color| {
            let color = Some(color.to_string()).filter(|c| !c.is_empty());
            drop(s.change_project(None, |p| p.theme.accent = color));
        },
    );
    if !own {
        return button.into();
    }
    let s = studio.clone();
    let code = bound_input(
        studio,
        "project:accent",
        "Accent color code",
        value.unwrap_or_default().to_string(),
        "#RRGGBB",
        move |text| {
            let text = format!("#{}", text.trim().trim_start_matches('#'));
            if style::parse_hex(&text).is_none() {
                return Err("Type six digits or letters from A to F, such as #3366CC.".into());
            }
            s.change_project(Some("project:accent"), |p| p.theme.accent = Some(text))
        },
    );
    pad(
        edges(0.0, 0.0, 0.0, 0.0),
        column([View::from(button), code])
            .spacing(4.0)
            .cross(CrossAlign::Stretch),
    )
    .into()
}
