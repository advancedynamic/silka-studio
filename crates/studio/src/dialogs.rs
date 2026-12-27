//! The questions the Studio asks.

use std::path::PathBuf;

use silka::core::view::tagged;
use silka::prelude::*;
use silka::widgets::overlay::OverlayBuilder;
use studio_model::document::PageId;
use studio_model::templates;

use crate::build_dialog::Stage;
use crate::files::{Next, Pick, Recovery};
use crate::kit::*;
use crate::project;
use crate::sketch::miniature;
use crate::studio::Studio;

#[derive(Debug, Clone, PartialEq)]
pub enum Dialog {
    New {
        template: &'static str,
        name: String,
        place: String,
        error: Option<String>,
    },
    SaveAs {
        name: String,
        place: String,
        error: Option<String>,
    },
    Unsaved(Next),
    /// Another program changed files, and there is unsaved work here.
    Changed,
    Restore(Recovery),
    DeletePage {
        page: PageId,
        name: String,
        uses: usize,
    },
    Project,
    /// The folder of the project is not there any more.
    Lost,
    Build,
    /// The service of the assistant.
    Assistant,
    /// A formula from a description.
    Formula,
    /// Something of a part of the window with a module of its own, such as the
    /// settings of one web service. See [`Studio::open_panel`].
    Panel(Panel),
    Message {
        title: String,
        text: String,
    },
}

/// A dialog whose content is a component of another module.
#[derive(Clone, Copy)]
pub struct Panel {
    pub title: &'static str,
    pub width: f32,
    pub view: fn(&BuildCtx) -> View,
}

impl PartialEq for Panel {
    fn eq(&self, other: &Self) -> bool {
        self.title == other.title
    }
}

impl std::fmt::Debug for Panel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Panel").field(&self.title).finish()
    }
}

impl Studio {
    /// Opens a dialog with `view` in it and a button to close it. What the view
    /// is about belongs in a signal of its module.
    pub fn open_panel(&self, title: &'static str, width: f32, view: fn(&BuildCtx) -> View) {
        self.dialog
            .set(Some(Dialog::Panel(Panel { title, width, view })));
    }

    pub fn close_dialog(&self) {
        self.dialog.set(None);
        self.draft.set(None);
        self.finish_typing();
    }

    /// Changes the name or the place in the open dialog.
    fn fill_in(&self, change: impl FnOnce(&mut String, &mut String)) {
        self.dialog.update(|dialog| {
            if let Some(
                Dialog::New {
                    name, place, error, ..
                }
                | Dialog::SaveAs { name, place, error },
            ) = dialog
            {
                change(name, place);
                *error = None;
            }
        });
    }

    /// Does what the dialog with a name and a place is for.
    fn submit(&self) {
        let result = match self.dialog.peek() {
            Some(Dialog::New {
                template,
                name,
                place,
                ..
            }) => self.create(template, &name, &place),
            Some(Dialog::SaveAs { name, place, .. }) => self.save_as(&name, &place),
            _ => return,
        };
        match result {
            Ok(()) => self.close_dialog(),
            Err(why) => self.dialog.update(|dialog| {
                if let Some(Dialog::New { error, .. } | Dialog::SaveAs { error, .. }) = dialog {
                    *error = Some(why);
                }
            }),
        }
    }
}

/// The fields for a name and a folder.
fn name_and_place(studio: &Studio, name: &str, place: &str, error: Option<&str>) -> Vec<View> {
    let (a, b, c, d, e) = (
        studio.clone(),
        studio.clone(),
        studio.clone(),
        studio.clone(),
        studio.clone(),
    );
    let browse = PathBuf::from(place);
    let mut parts = vec![
        named(
            "Name",
            tagged(
                "dialog",
                input(name, "Project name")
                    .key("name")
                    .on_change(move |text| {
                        let text = text.to_string();
                        a.fill_in(|name, _| *name = text);
                    })
                    .on_submit(move |_| b.submit()),
            ),
        ),
        named(
            "Place",
            row([
                View::from(expanded(
                    input(place, "Project folder")
                        .key("place")
                        .on_change(move |text| {
                            let text = text.to_string();
                            c.fill_in(|_, place| *place = text);
                        })
                        .on_submit(move |_| d.submit()),
                )),
                push("Choose…", true)
                    .on_press(move |_| {
                        let studio = e.clone();
                        e.ask(
                            Pick::Folder,
                            "Choose a place",
                            browse.clone(),
                            move |folder| {
                                studio.fill_in(|_, place| *place = folder.display().to_string());
                            },
                        );
                    })
                    .into(),
            ])
            .spacing(6.0)
            .cross(CrossAlign::Center),
        ),
    ];
    if let Some(error) = error {
        parts.push(named("", problem_text(error)));
    }
    parts
}

pub fn overlays(cx: &BuildCtx) -> Option<OverlayBuilder> {
    let studio: Studio = cx.expect_env();
    let open = studio.dialog.get()?;
    let s = || studio.clone();
    let (a, b, c, close) = (s(), s(), s(), s());
    let built = match open {
        Dialog::New {
            template,
            name,
            place,
            error,
        } => {
            let chosen = templates::template(template);
            let title = chosen.map_or("New project".into(), |t| format!("New project: {}", t.title));
            let mut parts = Vec::new();
            // An empty page has nothing to show.
            if let Some(t) = chosen.filter(|t| t.key != "blank") {
                parts.push(View::from(small(t.summary)));
                parts.push(framed(miniature(&t.project(&name), 400.0, 190.0)));
            }
            parts.extend(name_and_place(&studio, &name, &place, error.as_deref()));
            dialog(title)
                .key("new")
                .width(430.0)
                .content(column(parts).spacing(10.0).cross(CrossAlign::Stretch))
                .cancel("Cancel", move || a.close_dialog())
                .confirm("Create", move || b.submit())
        }
        Dialog::SaveAs { name, place, error } => dialog("Save a copy")
            .key("save as")
            .message("The copy is opened after this. The project you have open now stays as it was last saved.")
            .width(430.0)
            .content(
                column(name_and_place(&studio, &name, &place, error.as_deref()))
                    .spacing(10.0)
                    .cross(CrossAlign::Stretch),
            )
            .cancel("Cancel", move || a.close_dialog())
            .confirm("Save", move || b.submit()),
        Dialog::Unsaved(next) => {
            let name = studio.peek(|p| p.name.clone()).unwrap_or_default();
            let other = next.clone();
            dialog(format!("Save the changes in “{name}”?"))
                .key("unsaved")
                .message("Without saving, what you changed since the last time is lost.")
                .destructive("Don’t save", move || c.drop_and_leave(other.clone()))
                .cancel("Cancel", move || a.close_dialog())
                .confirm("Save", move || b.save_and_leave(next.clone()))
        }
        Dialog::Changed => dialog("Another program changed this project")
            .key("changed")
            .message(
                "You also have changes that are not saved. Keep yours, and the other ones are \
                 written over; or take the other ones, and yours are lost.",
            )
            .destructive("Take the other ones", move || {
                c.close_dialog();
                c.reload();
            })
            .cancel("Decide later", move || a.close_dialog())
            .confirm("Keep mine", move || {
                b.close_dialog();
                b.save_over();
            }),
        Dialog::Restore(recovery) => {
            let other = recovery.clone();
            dialog(format!("Restore “{}”?", recovery.name))
                .key("restore")
                .message(format!(
                    "The Studio stopped before your work was saved. There is a copy from {}.",
                    recovery.age()
                ))
                .destructive("Open as last saved", move || c.drop_recovery(&other))
                .cancel("Not now", move || a.close_dialog())
                .confirm("Restore", move || b.restore(&recovery))
        }
        Dialog::DeletePage { page, name, uses } => dialog(format!("Delete “{name}”?"))
            .key("delete page")
            .message(if uses == 1 {
                "One place in the project uses this page and stops working without it. You can \
                 undo this."
                    .to_string()
            } else {
                format!(
                    "{uses} places in the project use this page and stop working without it. You \
                     can undo this."
                )
            })
            .cancel("Cancel", move || a.close_dialog())
            .destructive("Delete", move || {
                b.close_dialog();
                b.delete_page(&page);
            }),
        Dialog::Lost => {
            let folder = studio.folder.get().unwrap_or_default();
            dialog("The folder of this project is gone")
                .key("lost")
                .message(format!(
                    "“{}” was moved, renamed or removed. Your work is still open here. Put the \
                     folder back, or save the project again; pictures that were in the folder \
                     have to be added again.",
                    crate::files::short_path(&folder)
                ))
                .cancel("Later", move || a.close_dialog())
                .action(action("Save somewhere else…").on_press(move || {
                    c.close_dialog();
                    c.ask_save_as();
                }))
                .confirm("Save it there again", move || {
                    b.close_dialog();
                    b.save_over();
                })
        }
        Dialog::Build => {
            let stage = studio.build.stage.get();
            let built = dialog(crate::build_dialog::title(&stage))
                .key("build")
                .width(460.0)
                .content(component("build", crate::build_dialog::build_form));
            match stage {
                Stage::Building(_) => built
                    .cancel("Stop", move || a.stop_build())
                    .confirm("Go on working", move || b.close_dialog()),
                Stage::Done(_) => built
                    .cancel("Close", move || a.close_dialog())
                    .confirm("Show the files", move || {
                        crate::build_dialog::reveal(&b);
                        b.close_dialog();
                    }),
                Stage::Choosing | Stage::Failed(_) => built
                    .cancel("Cancel", move || a.close_dialog())
                    .confirm("Build", move || b.start_build()),
            }
        }
        Dialog::Assistant => {
            let leave = s();
            return Some(
                dialog("Set up the assistant")
                    .key("assistant")
                    .width(460.0)
                    .content(component("assistant setup", crate::assistant::setup))
                    .cancel("Cancel", move || a.drop_setup())
                    .confirm("Save", move || b.save_setup())
                    .open(true)
                    .on_dismiss(move || leave.drop_setup())
                    .into(),
            );
        }
        Dialog::Formula => {
            let built = dialog("Write a formula")
                .key("formula")
                .width(440.0)
                .content(component("formula", crate::assistant::formula_dialog))
                .cancel("Cancel", move || a.close_formula());
            let leave = s();
            let built = if studio.has_formula() {
                built.confirm("Use this formula", move || b.take_formula())
            } else {
                built
            };
            return Some(
                built
                    .open(true)
                    .on_dismiss(move || leave.close_formula())
                    .into(),
            );
        }
        Dialog::Panel(panel) => dialog(panel.title)
            .key(panel.title)
            .width(panel.width)
            .content(component(panel.title, panel.view))
            .confirm("Done", move || a.close_dialog()),
        Dialog::Project => dialog("Project settings")
            .key("project")
            .width(500.0)
            .content(framed(component("settings", project::settings)))
            .confirm("Done", move || a.close_dialog()),
        Dialog::Message { title, text } => dialog(title)
            .key("message")
            .message(text)
            .confirm("OK", move || a.close_dialog()),
    };
    Some(
        built
            .open(true)
            .on_dismiss(move || close.close_dialog())
            .into(),
    )
}

fn framed(view: View) -> View {
    let t = active_theme();
    stack([view]).border(1.0, line_color(&t)).clip().into()
}
