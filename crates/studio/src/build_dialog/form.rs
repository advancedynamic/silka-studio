//! What is in the build dialog; its buttons are in [`crate::dialogs`].

use std::path::{Path, PathBuf};

use silka::core::view::{pad, tagged};
use silka::prelude::*;
use silka::widgets::menu::item;
use studio_package::{Built, Target};

use super::{is_mac, is_windows, show_in, BuildForm, Part, Parts, Stage};
use crate::files::{short_path, Pick};
use crate::inspector::image_popup;
use crate::kit::*;
use crate::settings::ProjectChoices;
use crate::studio::Studio;

/// The room for the form; what does not fit scrolls.
const HEIGHT: f32 = 430.0;

pub fn build_form(cx: &BuildCtx) -> View {
    let studio: Studio = cx.expect_env();
    let Some(form) = studio.build.form.get() else {
        return gap(0.0, 0.0);
    };
    match studio.build.stage.get() {
        Stage::Building(parts) => building(&parts),
        Stage::Done(parts) => done(&studio, &parts),
        Stage::Choosing => choosing(&studio, &form, None),
        Stage::Failed(why) => choosing(&studio, &form, Some(&why)),
    }
}

fn words(text: impl Into<String>) -> View {
    small(text).into()
}

fn choosing(studio: &Studio, form: &BuildForm, error: Option<&str>) -> View {
    let mut parts = vec![sized(
        f32::INFINITY,
        HEIGHT,
        scroll_view(pad(
            edges(0.0, 6.0, 0.0, 0.0),
            stretched([
                section(studio, "Systems", systems(studio, form)),
                section(studio, "About the application", about(studio, form)),
                section(studio, "Signing", signing(studio, form)),
                section(studio, "Where the files go", vec![place(studio, form)]),
            ]),
        ))
        .focusable(false),
    )];
    if let Some(error) = error {
        parts.push(pad(edges(8.0, 0.0, 0.0, 0.0), problem_text(error).size(12.0)).into());
    }
    stretched(parts)
}

fn systems(studio: &Studio, form: &BuildForm) -> Vec<View> {
    let mut out = Vec::new();
    for target in Target::ALL {
        let chosen = form.outputs(target);
        let s = studio.clone();
        let switch = small_switch(target.title(), chosen.is_some(), move |on| {
            s.change_build(|f| f.set_target(target, on));
        });
        out.push(
            row([wide(34.0, switch), cut(body(target.title()))])
                .spacing(8.0)
                .cross(CrossAlign::Center)
                .key(target.key())
                .into(),
        );
        let Some(outputs) = chosen else { continue };
        for &output in target.outputs() {
            let refused = output.available_here(target).err();
            let s = studio.clone();
            let name = format!("{} for {}", output.title(), target.title());
            let control = if refused.is_some() {
                gap(34.0, FIELD)
            } else {
                wide(
                    34.0,
                    small_switch(&name, outputs.contains(&output), move |on| {
                        s.change_build(|f| f.set_output(target, output, on));
                    }),
                )
            };
            let help = refused.unwrap_or_else(|| output.help().into());
            out.push(
                pad(
                    edges(0.0, 0.0, 3.0, 26.0),
                    row([
                        control,
                        expanded(
                            column([
                                View::from(pad(edges(3.0, 0.0, 0.0, 0.0), body(output.title()))),
                                words(help),
                            ])
                            .cross(CrossAlign::Stretch),
                        )
                        .into(),
                    ])
                    .spacing(8.0)
                    .cross(CrossAlign::Start),
                )
                .key(format!("{} {}", target.key(), output.key()))
                .into(),
            );
        }
    }
    out
}

/// A version the systems understand: numbers with dots between them.
pub(super) fn version_defect(version: &str) -> Option<&'static str> {
    let parts: Vec<_> = version.split('.').collect();
    let fine = parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.len() <= 5 && p.bytes().all(|b| b.is_ascii_digit()));
    (!fine).then_some("Use three numbers with dots between them, such as 1.2.0.")
}

pub(super) fn identifier_note(id: &str) -> Option<&'static str> {
    if id.starts_with("com.example.") {
        return Some(
            "This is still an example. Choose your own before you give the application to others, \
             and keep it after that: the systems know the application by it.",
        );
    }
    let fine = id.split('.').count() >= 2
        && id.split('.').all(|part| {
            part.starts_with(|c: char| c.is_ascii_alphabetic())
                && part.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        });
    (!fine).then_some(
        "Use letters, digits and dashes with dots between the parts, such as com.company.orders.",
    )
}

fn about(studio: &Studio, form: &BuildForm) -> Vec<View> {
    let (id, version, icon) = studio
        .read(|p| (p.id.clone(), p.version.clone(), p.icon.clone()))
        .unwrap_or_default();
    let s = studio.clone();
    let identifier = bound_input(
        studio,
        "build:id",
        "Identifier",
        id.clone(),
        "com.company.application",
        move |text| {
            let text = text.trim().to_string();
            if text.is_empty() {
                return Err("This cannot be empty.".into());
            }
            s.change_project(Some("build:id"), |p| p.id = text)
        },
    );
    let s = studio.clone();
    let number = bound_input(
        studio,
        "build:version",
        "Version",
        version.clone(),
        "1.0.0",
        move |text| {
            let text = text.trim().to_string();
            if let Some(why) = version_defect(&text) {
                return Err(why.into());
            }
            s.change_project(Some("build:version"), |p| p.version = text)
        },
    );
    let s = studio.clone();
    let picture = image_popup(
        studio,
        "Icon of the application",
        icon.as_deref().unwrap_or(""),
        false,
        move |path| {
            let path = path.map(str::to_string);
            drop(s.change_project(None, |p| p.icon = path));
        },
    );
    let s = studio.clone();
    let publisher = input(&form.choices.publisher, "Publisher")
        .placeholder("Your name or your company")
        .on_change(move |text| {
            let text = text.to_string();
            s.change_build(|f| f.choices.publisher = text);
        });
    let mut out = vec![named(
        "Version",
        noted(
            number,
            "Raise it for every version you give to others. Then an installed one is replaced.",
        ),
    )];
    out.push(named(
        "Identifier",
        // Always the same shape, so that the cursor stays while the note goes.
        noted(identifier, identifier_note(&id).unwrap_or_default()),
    ));
    out.push(named(
        "Icon",
        noted(
            picture,
            "Square, and at least 512 points wide. Without one the first letter is used.",
        ),
    ));
    out.push(named(
        "Publisher",
        noted(
            publisher.into(),
            "Shown by Windows and Linux as the maker. Remembered on this computer.",
        ),
    ));
    out
}

fn noted(control: View, note: &str) -> View {
    let mut parts = vec![control];
    if !note.is_empty() {
        parts.push(pad(edges(2.0, 0.0, 3.0, 1.0), small(note)).into());
    }
    stretched(parts)
}

fn signing(studio: &Studio, form: &BuildForm) -> Vec<View> {
    let own = &form.choices;
    let mut out = Vec::new();
    let field = |label: &str, value: &str, hint: &str, put: fn(&mut ProjectChoices, String)| {
        let s = studio.clone();
        named(
            label,
            input(value, label)
                .placeholder(hint)
                .on_change(move |text| {
                    let text = text.to_string();
                    s.change_build(|f| put(&mut f.choices, text));
                }),
        )
    };
    if form.is_for(is_mac) {
        let s = studio.clone();
        out.push(named(
            "Mac",
            choices(
                "Signing for Macs",
                &[(false, "Not signed"), (true, "With my Developer ID")],
                own.mac_on,
                move |on| {
                    s.change_build(|f| f.choices.mac_on = on);
                    if on {
                        s.find_identities();
                    }
                },
            ),
        ));
        if own.mac_on {
            out.push(named("Certificate", identities(studio, own)));
            out.push(field(
                "Apple check",
                &own.notary_profile,
                "Name of the stored sign-in",
                |c, text| c.notary_profile = text,
            ));
        }
        out.push(words(match (own.mac_on, own.notary_profile.trim()) {
            (false, _) => {
                "On other Macs the first start is refused. People then have to open System \
                 Settings, Privacy & Security, and choose “Open Anyway”. For less trouble you \
                 need a Developer ID, which is part of the paid Apple Developer Program."
            }
            (true, "") => {
                "Without the check by Apple, other Macs still refuse the first start, but they \
                 show your name. A developer can store the sign-in for the check once with \
                 “notarytool store-credentials”; type the name it was stored under here."
            }
            (true, _) => {
                "Apple checks the application, which takes a few minutes and needs the internet. \
                 After that it starts on other Macs with one question the first time."
            }
        }));
    }
    if form.is_for(is_windows) {
        let windows = &own.windows;
        let s = studio.clone();
        out.push(named(
            "Windows",
            choices(
                "Signing for Windows",
                &[(false, "Not signed"), (true, "With my certificate")],
                windows.on,
                move |on| {
                    s.change_build(|f| {
                        let own = &mut f.choices.windows;
                        own.on = on;
                        if on && own.time.is_empty() {
                            own.time = "http://timestamp.digicert.com".into();
                            own.files = !cfg!(windows);
                        }
                    });
                },
            ),
        ));
        if windows.on {
            let s = studio.clone();
            out.push(named(
                "Certificate is",
                choices(
                    "Where the certificate is",
                    &[(false, "In Windows"), (true, "In a file or on a stick")],
                    windows.files,
                    move |files| s.change_build(|f| f.choices.windows.files = files),
                ),
            ));
            let hint = if windows.files {
                "The place of osslsigncode"
            } else {
                "The place of signtool.exe"
            };
            out.push(field("Program", &windows.program, hint, |c, text| {
                c.windows.program = text;
            }));
            if windows.files {
                out.push(field(
                    "Certificate",
                    &windows.certificate,
                    "The file with the certificate",
                    |c, text| c.windows.certificate = text,
                ));
                out.push(field(
                    "Key",
                    &windows.key,
                    "The file of the key, or pkcs11:…",
                    |c, text| c.windows.key = text,
                ));
            } else {
                out.push(field(
                    "Name on it",
                    &windows.subject,
                    "Your company",
                    |c, text| c.windows.subject = text,
                ));
            }
            out.push(field(
                "Time server",
                &windows.time,
                "http://…",
                |c, text| c.windows.time = text,
            ));
        }
        out.push(words(if windows.on {
            "Windows shows your name as the maker. A new certificate can still give a warning \
             until enough people started the application. A password is never asked or stored \
             here."
        } else {
            "On other computers Windows shows “Windows protected your PC”. People then have to \
             choose “More info” and “Run anyway”. A certificate for signing programs, which a \
             certificate company sells, makes that rarer."
        }));
    }
    if out.is_empty() {
        out.push(words("Applications for Linux are not signed."));
    }
    out
}

fn identities(studio: &Studio, own: &ProjectChoices) -> View {
    let Some(found) = studio.build.identities.get() else {
        return pad(
            edges(4.0, 0.0, 4.0, 0.0),
            faint("Looking for certificates…"),
        )
        .into();
    };
    if found.is_empty() {
        return pad(
            edges(4.0, 0.0, 4.0, 0.0),
            small(
                "There is no “Developer ID Application” certificate in the keychain of this Mac. \
                 Make one at developer.apple.com and open it with a double click.",
            ),
        )
        .into();
    }
    let short = |name: &str| {
        name.trim_start_matches("Developer ID Application: ")
            .to_string()
    };
    let shown = if own.mac_identity.is_empty() {
        "Choose…".into()
    } else {
        short(&own.mac_identity)
    };
    let (now, s) = (own.mac_identity.clone(), studio.clone());
    popup_button(
        studio,
        "Certificate for Macs",
        body(&shown),
        &shown,
        move || {
            found
                .iter()
                .map(|name| item(name.as_str(), short(name)).radio(*name == now).into())
                .collect()
        },
        move |name| {
            let name = name.to_string();
            s.change_build(|f| f.choices.mac_identity = name);
        },
    )
    .into()
}

fn place(studio: &Studio, form: &BuildForm) -> View {
    let (s, place) = (studio.clone(), form.place.clone());
    named(
        "Folder",
        row([
            cut(body(end_of_path(&form.place))),
            push("Choose…", true)
                .on_press(move |_| {
                    let studio = s.clone();
                    s.ask(
                        Pick::Folder,
                        "Choose a folder",
                        nearest(&place),
                        move |folder| studio.change_build(|f| f.place = folder),
                    );
                })
                .into(),
        ])
        .spacing(6.0)
        .cross(CrossAlign::Center),
    )
}

/// The last folders of a path, which are the ones the user knows.
pub(super) fn end_of_path(path: &Path) -> String {
    let whole = short_path(path);
    if whole.chars().count() <= 34 {
        return whole;
    }
    let names: Vec<_> = path
        .iter()
        .map(|name| name.to_string_lossy().into_owned())
        .collect();
    let last = names.len().saturating_sub(2);
    format!("…/{}", names[last..].join("/"))
}

/// The folder itself, or the first one around it that is there.
pub(super) fn nearest(folder: &Path) -> PathBuf {
    folder
        .ancestors()
        .find(|p| p.is_dir())
        .map(PathBuf::from)
        .unwrap_or_default()
}

fn building(parts: &Parts) -> View {
    let rows = parts.iter().map(|(target, part)| {
        let (fraction, words) = match part {
            Part::Waiting => (0.0, "Waits for the one before it".to_string()),
            Part::Working(None) => (0.0, "Starting…".into()),
            Part::Working(Some(progress)) => (progress.fraction, progress.message.clone()),
            Part::Ready(_) => (1.0, "Ready".into()),
            Part::Failed(why, _) => (1.0, why.clone()),
            Part::Stopped => (0.0, "Stopped".into()),
        };
        let bar: View = match part {
            Part::Waiting | Part::Failed(..) | Part::Stopped => gap(0.0, 0.0),
            _ => tagged(
                format!("progress {}", target.key()),
                progress_bar(fraction).label(target.title()),
            ),
        };
        let below: View = if matches!(part, Part::Failed(..)) {
            problem_text(words).into()
        } else {
            small(words).into()
        };
        View::from(
            column([View::from(body(target.title())), bar, below])
                .spacing(4.0)
                .cross(CrossAlign::Stretch)
                .key(target.key()),
        )
    });
    column(rows).spacing(12.0).cross(CrossAlign::Stretch).into()
}

fn done(studio: &Studio, parts: &Parts) -> View {
    let mut out: Vec<View> = Vec::new();
    // What is true for several systems is said once, at the top.
    let notes = parts.iter().filter_map(|(_, part)| match part {
        Part::Ready(built) => Some(&built.notes),
        _ => None,
    });
    let mut all: Vec<&String> = notes.flatten().collect();
    all.sort_unstable();
    let mut shared: Vec<&String> = all
        .windows(2)
        .filter(|w| w[0] == w[1])
        .map(|w| w[0])
        .collect();
    shared.dedup();
    for (target, part) in parts {
        let mut rows = vec![small(target.title()).font_semibold().into()];
        match part {
            Part::Ready(built) => rows.extend(files(studio, built, &shared)),
            Part::Failed(why, details) => {
                rows.push(problem_text(why).size(12.0).into());
                rows.extend(
                    details
                        .as_ref()
                        .map(|d| words(crate::preview::log::clean(d))),
                );
            }
            _ => rows.push(words("Stopped before it was ready.")),
        }
        out.push(
            column(rows)
                .spacing(3.0)
                .cross(CrossAlign::Stretch)
                .key(target.key())
                .into(),
        );
    }
    let count: usize = parts
        .iter()
        .map(|(_, part)| match part {
            Part::Ready(built) => built.files.len() + built.notes.len() * 2 + 1,
            _ => 2,
        })
        .sum();
    if !shared.is_empty() {
        let mut rows = vec![small("Good to know").font_semibold().into()];
        rows.extend(shared.iter().map(|note| words(note.as_str())));
        // First, because the list of files can be longer than the dialog.
        out.insert(
            0,
            column(rows)
                .spacing(3.0)
                .cross(CrossAlign::Stretch)
                .key("notes")
                .into(),
        );
    }
    let list = column(out).spacing(12.0).cross(CrossAlign::Stretch);
    if count > 12 {
        sized(f32::INFINITY, HEIGHT, scroll_view(list))
    } else {
        list.into()
    }
}

fn files(studio: &Studio, built: &Built, shared: &[&String]) -> Vec<View> {
    let mut out: Vec<View> = built
        .files
        .iter()
        .map(|file| {
            let name = file
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            let (s, own) = (studio.clone(), file.clone());
            row([
                cut(body(&name)),
                push(show_in(), true)
                    .key(name)
                    .on_press(move |_| s.show_file(&own))
                    .into(),
            ])
            .spacing(8.0)
            .cross(CrossAlign::Center)
            .into()
        })
        .collect();
    let own = built.notes.iter().filter(|note| !shared.contains(note));
    out.extend(own.map(|note| words(note.as_str())));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_path_keeps_the_end_that_is_known() {
        assert_eq!(end_of_path(Path::new("/a/b")), "/a/b");
        let long = Path::new("/some/very/long/way/to/get/to/projects/Sales builds");
        assert_eq!(end_of_path(long), "…/projects/Sales builds");
    }

    #[test]
    fn versions_and_identifiers_are_checked() {
        assert_eq!(version_defect("1.0.12"), None);
        for bad in ["1", "1.0", "1.0.x", "1..0", "v1.0.0", ""] {
            assert!(version_defect(bad).is_some(), "{bad}");
        }
        assert_eq!(identifier_note("com.my-shop.orders"), None);
        for bad in [
            "com.example.shop",
            "shop",
            "com.my shop",
            "com..x",
            "com.1x",
        ] {
            assert!(identifier_note(bad).is_some(), "{bad}");
        }
    }
}
