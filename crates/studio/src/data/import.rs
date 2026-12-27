//! Web services from what people have at hand: a description, a collection, a
//! command from a documentation, or an answer.

use std::collections::BTreeSet;

use silka::core::view::pad;
use silka::prelude::*;
use silka::widgets::ToastTone;
use studio_model::import::{self, Imported};
use studio_model::{DataSource, Edit, ProjectSettings, Purpose, SignIn, SourceKind};

use super::editor::{choose_file, frame, kept, part, text_or_file};
use crate::files::Pick;
use crate::kit::*;
use crate::studio::Studio;

pub(crate) const TITLE: &str = "Read a web service";

/// What is filled in here.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct ImportForm {
    pub typed: String,
    /// Where a pasted answer came from.
    pub address: String,
    pub read: Option<Result<Imported, String>>,
    /// The sources that are not wanted, by their place.
    pub without: BTreeSet<usize>,
    pub sign_in: bool,
}

impl ImportForm {
    fn read(&mut self) {
        if self.typed.trim().is_empty() {
            self.read = None;
            return;
        }
        let read = text_or_file(&self.typed).and_then(|text| {
            let first = import::import(&text).map_err(|why| why.to_string())?;
            // Only a bare answer has no address of its own.
            let is_bare = first.sources.iter().all(|s| match &s.kind {
                SourceKind::Rest(rest) => rest.base_url.is_empty(),
                _ => false,
            });
            if is_bare && !self.address.trim().is_empty() {
                import::answer(&text, &self.address).map_err(|why| why.to_string())
            } else {
                Ok(first)
            }
        });
        self.without.clear();
        self.read = Some(read);
    }
}

impl Studio {
    /// Opens the dialog that reads a description or an answer.
    pub fn import_service(&self) {
        self.data.start_over();
        self.data.import.set(ImportForm::default());
        self.open_panel(TITLE, 720.0, view);
    }

    fn take_import(&self) {
        let form = self.data.import.peek();
        let Some(Ok(mut read)) = form.read else {
            return;
        };
        let mut at = 0;
        read.sources.retain(|_| {
            at += 1;
            !form.without.contains(&(at - 1))
        });
        let Some(first) = read.sources.first().map(|s| s.name.clone()) else {
            return;
        };
        let taken = |name: &str| self.free_data_name(name) != name;
        read.fit(&taken);
        let first = read.sources.first().map_or(first, |s| s.name.clone());
        // The one with records is worth looking at, more than signing in.
        let has_rows = |source: &&DataSource| matches!(&source.kind, SourceKind::Rest(rest) if rest.operation_for(Purpose::List).is_some());
        let shown = read.sources.iter().find(has_rows);
        let shown = shown.map_or(first.clone(), |s| s.name.clone());
        let count = read.sources.len();
        let edits = self.peek(|p| {
            let sources = p.sources.iter().cloned().chain(read.sources).collect();
            let mut edits = vec![Edit::SetSources { sources }];
            if let (true, None, Some(oauth)) = (form.sign_in, &p.sign_in, read.oauth) {
                let mut settings = ProjectSettings::of(p);
                let mut sign_in = SignIn::new(&first, "", p.start_page.clone());
                sign_in.oauth = Some(oauth);
                settings.sign_in = Some(sign_in);
                edits.push(Edit::UpdateProject {
                    settings: Box::new(settings),
                });
            }
            edits
        });
        if self
            .edit_all("Read a web service", edits.unwrap_or_default())
            .is_none()
        {
            return;
        }
        self.data.import.set(ImportForm::default());
        self.say(
            ToastTone::Success,
            if count == 1 {
                "The data is added".to_string()
            } else {
                format!("{count} kinds of data are added")
            },
        );
        self.edit_source(&shown);
    }
}

fn view(cx: &BuildCtx) -> View {
    let studio: Studio = cx.expect_env();
    let state = studio.data.import;
    let form = state.get();
    let take_text = move |text: &str| {
        let text = text.to_string();
        state.update(|form| {
            form.typed = text;
            form.read();
        });
    };
    let file = choose_file(
        &studio,
        Pick::File("Descriptions", &["json", "yaml", "yml", "txt"]),
        take_text,
    );
    let typed = text_area(form.typed.clone())
        .key("import")
        .label("Description, command or answer")
        .placeholder(
            "Choose the file the maker of the service gave you, or paste it here: an OpenAPI \
             description, a Postman collection, a curl command, or a JSON answer.",
        )
        .rows(9)
        .on_change(take_text);
    let mut parts: Vec<View> = vec![
        small(
            "Passwords and keys in the text are left out. Their place gets a name, and each \
             person enters their own.",
        )
        .into(),
        align_start(file),
        typed.into(),
    ];
    let bare = match &form.read {
        Some(Ok(read)) => read.sources.iter().all(|s| match &s.kind {
            SourceKind::Rest(rest) => rest.base_url.is_empty(),
            _ => false,
        }),
        _ => false,
    };
    if bare || !form.address.is_empty() {
        parts.push(named(
            "It came from",
            input(form.address.clone(), "Address the answer came from")
                .key("import address")
                .placeholder("https://api.example.com/v1/customers")
                .on_change(move |text| {
                    let text = text.to_string();
                    state.update(|form| {
                        form.address = text;
                        form.read();
                    });
                }),
        ));
    }
    let mut ready = false;
    match &form.read {
        None => {}
        Some(Err(why)) => parts.push(problem_text(why).into()),
        Some(Ok(read)) => {
            ready = form.without.len() < read.sources.len();
            let mut rows: Vec<View> = Vec::new();
            for (i, source) in read.sources.iter().enumerate() {
                let requests = match &source.kind {
                    SourceKind::Rest(rest) => rest
                        .operations
                        .iter()
                        .map(|op| op.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", "),
                    _ => String::new(),
                };
                let on = !form.without.contains(&i);
                rows.push(
                    row([
                        small_switch(&format!("Take {}", source.name), on, move |on| {
                            state.update(|form| {
                                if on {
                                    form.without.remove(&i);
                                } else {
                                    form.without.insert(i);
                                }
                            });
                        }),
                        kept(
                            160.0,
                            pad(edges(4.0, 0.0, 0.0, 0.0), cut(body(&source.name))),
                        ),
                        expanded(pad(
                            edges(5.0, 0.0, 0.0, 0.0),
                            small(format!(
                                "{requests} · {} fields",
                                source.known_fields().len()
                            )),
                        ))
                        .into(),
                    ])
                    .spacing(8.0)
                    .cross(CrossAlign::Start)
                    .into(),
                );
            }
            let has_sign_in = studio.read(|p| p.sign_in.is_some()) == Some(true);
            if read.oauth.is_some() && !has_sign_in {
                rows.push(named(
                    "Signing in",
                    row([
                        small_switch("Set up signing in with this service", form.sign_in, {
                            move |on| state.update(|form| form.sign_in = on)
                        }),
                        pad(
                            edges(5.0, 0.0, 0.0, 0.0),
                            small("Set up signing in with this service, in the browser."),
                        )
                        .into(),
                    ])
                    .spacing(8.0),
                ));
            }
            parts.push(part("What was found", "", rows));
            if !read.notes.is_empty() {
                parts.push(part(
                    "Good to know",
                    "",
                    read.notes.iter().map(|note| small(note).into()).collect(),
                ));
            }
        }
    }
    let s = studio.clone();
    parts.push(
        row([View::from(
            push("Add to the data", ready).on_press(move |_| s.take_import()),
        )])
        .into(),
    );
    frame(
        &studio,
        Vec::new(),
        column(parts).spacing(8.0).cross(CrossAlign::Stretch).into(),
    )
}
