//! Handing the application to a developer, as a Rust project.

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::Arc;

use silka::core::signals::{Runtime, Signal};
use silka::core::view::pad;
use silka::prelude::*;
use silka::widgets::ToastTone;
use studio_export::{export, ExportError, ExportOptions, ExportReport, SilkaSource};
use studio_model::document::Project;

use super::form::{end_of_path, nearest};
use super::show_in;
use crate::files::{folder_name, Pick};
use crate::kit::*;
use crate::studio::Studio;

/// What an export needs.
pub struct ExportOrder {
    pub project: Project,
    pub folder: PathBuf,
    pub out: PathBuf,
    pub options: ExportOptions,
}

/// How the export went.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Exported {
    #[default]
    NotYet,
    Working,
    Done(ExportReport),
    Failed(String),
}

type Exporter = Arc<dyn Fn(&ExportOrder) -> Result<ExportReport, ExportError> + Send + Sync>;

pub struct ExportState {
    pub place: Signal<PathBuf>,
    pub state: Signal<Exported>,
    exporter: RefCell<Exporter>,
}

impl ExportState {
    pub fn new(rt: &Runtime) -> Self {
        Self {
            place: rt.signal(PathBuf::new()),
            state: rt.signal(Exported::NotYet),
            exporter: RefCell::new(Arc::new(|order| {
                export(&order.project, &order.folder, &order.out, &order.options)
            })),
        }
    }

    /// Exports with something else; for tests.
    pub fn export_with(
        &self,
        exporter: impl Fn(&ExportOrder) -> Result<ExportReport, ExportError> + Send + Sync + 'static,
    ) {
        *self.exporter.borrow_mut() = Arc::new(exporter);
    }
}

/// Where the exported project finds the framework: the published one, or a
/// copy on this computer for whoever works on the framework itself.
fn silka_source() -> SilkaSource {
    match std::env::var_os("SILKA_STUDIO_SILKA").filter(|path| !path.is_empty()) {
        Some(path) => SilkaSource::Path(path.into()),
        None => SilkaSource::Version("0.1".into()),
    }
}

impl Studio {
    pub fn ask_export(&self) {
        let name = self.peek(|p| p.name.clone()).unwrap_or_default();
        let place = self.project_choices().export_place.unwrap_or_else(|| {
            self.default_place()
                .join(format!("{} in Rust", folder_name(&name)))
        });
        let own = &self.build.export;
        own.place.set(place);
        if own.state.peek_with(|s| *s != Exported::Working) {
            own.state.set(Exported::NotYet);
        }
        self.open_panel("Export as a Rust project", 500.0, export_form);
    }

    /// Writes the project as it is on the page now, saved or not.
    pub fn start_export(&self, overwrite: bool) {
        self.finish_typing();
        let own = &self.build.export;
        let (Some(project), Some(folder), Some(tasks)) = (
            self.peek(Clone::clone),
            self.folder.peek(),
            self.tasks.get(),
        ) else {
            return;
        };
        if own.state.peek_with(|s| *s == Exported::Working) {
            return;
        }
        let out = own.place.peek();
        let mut choices = self.project_choices();
        choices.export_place = Some(out.clone());
        self.keep_choices(&choices);
        own.state.set(Exported::Working);
        let order = ExportOrder {
            project,
            folder,
            out,
            options: ExportOptions {
                silka: silka_source(),
                overwrite_changed: overwrite,
            },
        };
        let (exporter, studio) = (own.exporter.borrow().clone(), self.clone());
        tasks.spawn_blocking(
            move |_| exporter(&order).map_err(|error| error.to_string()),
            move |done| {
                let state = match done {
                    Ok(report) => {
                        studio.say(ToastTone::Success, "The Rust project is written.");
                        Exported::Done(report)
                    }
                    Err(why) => Exported::Failed(why),
                };
                studio.build.export.state.set(state);
            },
        );
    }
}

fn words(text: impl Into<String>) -> View {
    small(text).size(12.0).into()
}

fn export_form(cx: &BuildCtx) -> View {
    let studio: Studio = cx.expect_env();
    let own = &studio.build.export;
    let place = own.place.get();
    let state = own.state.get();
    let free = state != Exported::Working;
    let (choose, write, start) = (studio.clone(), studio.clone(), nearest(&place));
    let again = matches!(state, Exported::Done(_));
    let mut parts = vec![
        words(
            "For a developer who goes on where the Studio ends. The result is source code: it \
             needs the Rust tools to become an application, and what is changed there does not \
             come back into the Studio. You can export again later; files a developer changed \
             are then left alone.",
        ),
        named(
            "Folder",
            row([
                cut(body(end_of_path(&place))),
                push("Choose…", free)
                    .on_press(move |_| {
                        let studio = choose.clone();
                        choose.ask(
                            Pick::Folder,
                            "Choose an empty folder",
                            start.clone(),
                            move |folder| {
                                studio.build.export.place.set(folder);
                                studio.build.export.state.set(Exported::NotYet);
                            },
                        );
                    })
                    .into(),
                push(if again { "Export again" } else { "Export" }, free)
                    .on_press(move |_| write.start_export(false))
                    .into(),
            ])
            .spacing(6.0)
            .cross(CrossAlign::Center),
        ),
    ];
    match &state {
        Exported::NotYet => {}
        Exported::Working => parts.push(faint("Writing the files…").into()),
        Exported::Failed(why) => parts.push(problem_text(why).size(12.0).into()),
        Exported::Done(report) => parts.push(result(&studio, report, &place)),
    }
    column(parts)
        .spacing(10.0)
        .cross(CrossAlign::Stretch)
        .into()
}

fn result(studio: &Studio, report: &ExportReport, place: &std::path::Path) -> View {
    let mut lines: Vec<View> = Vec::new();
    let head = |title: &str| View::from(pad(edges(6.0, 0.0, 2.0, 0.0), strong(title).size(12.0)));
    let entry = |text: String| View::from(pad(edges(1.0, 0.0, 2.0, 10.0), text_line(text)));
    let count = report.written.len() + report.unchanged.len();
    if report.todos.is_empty() {
        lines.push(words(format!(
            "{count} files. Everything of the application is in them; there is nothing a \
             developer has to finish."
        )));
    } else {
        lines.push(words(format!("{count} files.")));
        lines.push(head("What a developer has to finish"));
        lines.extend(
            report
                .todos
                .iter()
                .map(|todo| entry(format!("{}: {}", todo.place, todo.message))),
        );
    }
    if !report.kept.is_empty() {
        lines.push(head("Changed by a developer, so left as they are"));
        lines.extend(report.kept.iter().map(|p| entry(p.display().to_string())));
        let over = studio.clone();
        lines.push(
            pad(
                edges(3.0, 0.0, 2.0, 10.0),
                row([push("Write over these as well", true)
                    .on_press(move |_| over.start_export(true))]),
            )
            .into(),
        );
    }
    if !report.obsolete.is_empty() {
        lines.push(head("Not needed any more; delete them when you like"));
        lines.extend(
            report
                .obsolete
                .iter()
                .map(|p| entry(p.display().to_string())),
        );
    }
    let (s, own) = (studio.clone(), place.join("README.md"));
    lines.push(
        pad(
            edges(8.0, 0.0, 0.0, 0.0),
            row([push(show_in(), true).on_press(move |_| s.show_file(&own))]),
        )
        .into(),
    );
    let long = report.todos.len() + report.kept.len() + report.obsolete.len() > 8;
    let list = stretched(lines);
    if long {
        sized(f32::INFINITY, 300.0, scroll_view(list))
    } else {
        list
    }
}

fn text_line(words: String) -> View {
    text(words).size(12.0).text_color(ColorToken::Label).into()
}
