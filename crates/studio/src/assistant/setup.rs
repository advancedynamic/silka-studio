//! The dialog to choose the service that does the thinking.

use silka::core::view::tagged;
use silka::prelude::*;
use silka::widgets::menu::item;
use studio_assistant::http::{clean_address, HttpService, Key};
use studio_assistant::{try_out, Cancel};

use super::keep::{place, Chosen};
use crate::kit::*;
use crate::studio::Studio;

/// Where a model that runs on the same computer usually answers.
const HERE: &str = "http://localhost:11434/v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Where {
    Here,
    #[default]
    Other,
}

/// How the last test went.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Tested {
    #[default]
    Not,
    Busy,
    Good(String),
    Bad(String),
}

/// What is filled in in the dialog. The key is only here until it is saved.
#[derive(Clone, PartialEq, Default)]
pub struct Setup {
    pub place: Where,
    pub address: String,
    pub model: String,
    pub key: String,
    pub examples: bool,
    /// The models the service has, once it has told.
    pub models: Vec<String>,
    pub tested: Tested,
    /// Goes up when something is changed, so an old test can tell.
    number: u64,
}

impl std::fmt::Debug for Setup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Not the key, wherever this ends up.
        f.debug_struct("Setup")
            .field("address", &self.address)
            .finish_non_exhaustive()
    }
}

impl Setup {
    pub(super) fn of(service: &Chosen) -> Self {
        let here = service.place() == "this computer";
        Self {
            place: if here { Where::Here } else { Where::Other },
            address: service.address.clone(),
            model: service.model.clone(),
            examples: service.examples,
            ..Self::default()
        }
    }
}

impl Studio {
    fn fill_setup(&self, change: impl FnOnce(&mut Setup)) {
        self.assistant.setup.update(|setup| {
            change(setup);
            setup.number += 1;
            setup.tested = Tested::Not;
        });
    }

    fn choose_place(&self, to: Where) {
        self.fill_setup(|setup| {
            if setup.place != to {
                setup.place = to;
                setup.address = match to {
                    Where::Here => HERE.into(),
                    Where::Other => String::new(),
                };
                setup.model.clear();
                setup.key.clear();
                setup.models.clear();
            }
        });
    }

    /// The service as it is filled in, and how to get at its key.
    fn way_of_setup(&self, setup: &Setup) -> Result<(super::Way, String), String> {
        let mut way = self.way();
        way.chosen.address = clean_address(&setup.address)?;
        way.chosen.model = setup.model.trim().to_string();
        Ok((way, setup.key.trim().to_string()))
    }

    /// Asks for the models and for one short answer.
    pub fn test_assistant(&self) {
        let setup = self.assistant.setup.peek();
        if setup.tested == Tested::Busy {
            return;
        }
        let (way, key) = match self.way_of_setup(&setup) {
            Ok(way) => way,
            Err(why) => {
                self.assistant
                    .setup
                    .update(|setup| setup.tested = Tested::Bad(why));
                return;
            }
        };
        let Some(tasks) = self.tasks.get() else {
            return;
        };
        self.assistant
            .setup
            .update(|setup| setup.tested = Tested::Busy);
        let (studio, number) = (self.clone(), setup.number);
        tasks.spawn_blocking(
            move |_| {
                let service = if key.is_empty() {
                    way.service()
                } else {
                    HttpService::new(&way.chosen.address, &way.chosen.model, Key::new(key))
                };
                match service {
                    Ok(service) => test(&service, &way.chosen.model),
                    Err(why) => (Vec::new(), Tested::Bad(why)),
                }
            },
            move |(models, tested)| {
                studio.assistant.setup.update(|setup| {
                    if setup.number != number {
                        // Something else was filled in meanwhile.
                        if setup.tested == Tested::Busy {
                            setup.tested = Tested::Not;
                        }
                        return;
                    }
                    setup.models = models;
                    setup.tested = tested;
                    if let (true, [only]) = (setup.model.is_empty(), setup.models.as_slice()) {
                        setup.model.clone_from(only);
                    }
                });
            },
        );
    }

    /// Keeps what is filled in and closes the dialog.
    pub(crate) fn save_setup(&self) {
        let setup = self.assistant.setup.peek();
        let bad = |why: String| {
            self.assistant
                .setup
                .update(|setup| setup.tested = Tested::Bad(why))
        };
        let (way, key) = match self.way_of_setup(&setup) {
            Ok(way) => way,
            Err(why) => return bad(why),
        };
        if way.chosen.model.is_empty() {
            return bad("Choose a model. “Test” shows the ones the service has.".into());
        }
        let new = Chosen {
            examples: setup.examples,
            ..way.chosen.clone()
        };
        let studio = self.clone();
        let done = move |kept: Result<bool, String>| match kept {
            Ok(has_key) => {
                studio.change_service(|service| {
                    *service = new.clone();
                    if has_key {
                        service.keyed.insert(new.address.clone());
                    }
                });
                studio.assistant.setup.set(Setup::default());
                studio.close_dialog();
                studio.go_on_asking();
            }
            Err(why) => studio
                .assistant
                .setup
                .update(|setup| setup.tested = Tested::Bad(why)),
        };
        match self.tasks.get().filter(|_| !key.is_empty()) {
            // The keychain may ask the user, and the window must not wait.
            Some(tasks) => {
                tasks.spawn_blocking(
                    move |_| way.keys.write(&way.chosen.address, &key).map(|()| true),
                    done,
                );
            }
            None => done(Ok(false)),
        }
    }

    /// Closes the dialog; what waited for a service is not asked.
    pub(crate) fn drop_setup(&self) {
        if let Some(wish) = self.assistant.waiting.peek() {
            // The words were written with care.
            if self.folder.peek().is_some() && !wish.explain {
                self.assistant.words.set(wish.text);
            }
        }
        self.assistant.waiting.set(None);
        self.assistant.setup.set(Setup::default());
        self.close_dialog();
    }

    fn forget_key(&self) {
        let Ok(address) = clean_address(&self.assistant.setup.peek().address) else {
            return;
        };
        let (keys, own) = (self.way().keys, address.clone());
        let Some(tasks) = self.tasks.get() else {
            return;
        };
        let studio = self.clone();
        tasks.spawn_blocking(
            move |_| keys.forget(&own),
            move |done| match done {
                Ok(()) => studio.change_service(|service| {
                    service.keyed.remove(&address);
                }),
                Err(why) => studio.tell(Err(why)),
            },
        );
    }
}

fn test(service: &HttpService, model: &str) -> (Vec<String>, Tested) {
    let stop = Cancel::new();
    let models = service.models(&stop);
    if model.is_empty() {
        return match models {
            Ok(models) if models.is_empty() => (
                models,
                Tested::Bad("The service does not say which models it has. Type the name.".into()),
            ),
            Ok(models) => (
                models,
                Tested::Good("Connected. Now choose a model.".into()),
            ),
            Err(error) => (Vec::new(), Tested::Bad(error.to_string())),
        };
    }
    // Not every service has a list; what counts is whether it answers.
    let models = models.unwrap_or_default();
    let tested = match try_out(service, &stop) {
        Ok(true) => Tested::Good("It works.".into()),
        Ok(false) => Tested::Bad(
            "The model answers, but it does not use tools, so it can explain and not build. \
             Choose another one."
                .into(),
        ),
        Err(error) => Tested::Bad(error.to_string()),
    };
    (models, tested)
}

/// What goes out and what never does. The same words wherever it is asked.
pub(super) fn statement(address: &str, examples: bool) -> View {
    let to = if address.trim().is_empty() {
        "the service you choose".to_string()
    } else {
        place(address.trim())
    };
    let line = |head: &str, words: String| {
        column([
            View::from(small(head).font_semibold().text_color(ColorToken::Label)),
            small(words).into(),
        ])
        .spacing(1.0)
        .cross(CrossAlign::Stretch)
    };
    let rows = if examples {
        "example rows of tables, "
    } else {
        ""
    };
    let not = if examples { "" } else { "example rows, " };
    column([
        line(
            &format!("Sent to {to}"),
            format!(
                "What you write to the assistant, and how your project is built: its texts, {rows}\
                 and the names of pages, components, tables and fields."
            ),
        ),
        line(
            "Never sent",
            format!(
                "Passwords and keys, {not}the data of your users, addresses of web services and \
                 databases, pictures and folders."
            ),
        ),
    ])
    .spacing(6.0)
    .cross(CrossAlign::Stretch)
    .into()
}

pub(crate) fn setup(cx: &BuildCtx) -> View {
    let studio: Studio = cx.expect_env();
    let setup = studio.assistant.setup.get();
    let has_key = clean_address(&setup.address).is_ok_and(|address| {
        studio
            .assistant
            .service
            .with(|s| s.keyed.contains(&address))
    });
    let s = || studio.clone();
    let (turn, address, model, models, key, test, save, forget, examples) =
        (s(), s(), s(), s(), s(), s(), s(), s(), s());
    let mut parts = vec![
        small(
            "The assistant needs a language model. It can run on this computer, or at a service \
             where you have an account.",
        )
        .into(),
        choices(
            "Where the model runs",
            &[
                (Where::Here, "This computer (Ollama)"),
                (Where::Other, "Other service"),
            ],
            setup.place,
            move |to| turn.choose_place(to),
        ),
        named(
            "Address",
            tagged(
                "dialog",
                input(setup.address.clone(), "Address of the service")
                    .key("address")
                    .placeholder("https://…/v1")
                    .on_change(move |text| {
                        let text = text.to_string();
                        address.fill_setup(|setup| setup.address = text);
                    }),
            ),
        ),
    ];
    if setup.place == Where::Other {
        let hint = if has_key {
            "Kept in the keychain"
        } else {
            "The key of your account"
        };
        let mut row_parts = vec![View::from(expanded(
            input(setup.key.clone(), "Key")
                .key("key")
                .masked(true)
                .placeholder(hint)
                .on_change(move |text| {
                    let text = text.to_string();
                    key.fill_setup(|setup| setup.key = text);
                }),
        ))];
        if has_key {
            row_parts.push(
                push("Forget it", true)
                    .on_press(move |_| forget.forget_key())
                    .into(),
            );
        }
        parts.push(named(
            "Key",
            row(row_parts).spacing(6.0).cross(CrossAlign::Center),
        ));
    }
    let listed = setup.models.clone();
    let mut model_parts = vec![View::from(expanded(
        input(setup.model.clone(), "Model")
            .key("model")
            .placeholder("Name of the model")
            .on_change(move |text| {
                let text = text.to_string();
                model.fill_setup(|setup| setup.model = text);
            })
            .on_submit(move |_| save.save_setup()),
    ))];
    if !listed.is_empty() {
        let open = models.clone();
        model_parts.push(
            push("Choose…", true)
                .on_down()
                .on_press(move |press| {
                    let pick = models.clone();
                    let entries = listed
                        .iter()
                        .take(200)
                        .map(|name| item(name.as_str(), name.as_str()).into())
                        .collect();
                    open.popup_under(press.rect, entries, move |name| {
                        let name = name.to_string();
                        pick.fill_setup(|setup| setup.model = name);
                    });
                })
                .into(),
        );
    }
    parts.push(named(
        "Model",
        row(model_parts).spacing(6.0).cross(CrossAlign::Center),
    ));
    let busy = setup.tested == Tested::Busy;
    let news = match &setup.tested {
        Tested::Not => small(""),
        Tested::Busy => small("Trying it out…"),
        Tested::Good(words) => small(words).text_color(ColorToken::Success),
        Tested::Bad(words) => problem_text(words),
    };
    parts.push(named(
        "",
        row([
            push("Test", !busy && !setup.address.trim().is_empty())
                .on_press(move |_| test.test_assistant())
                .into(),
            View::from(expanded(news)),
        ])
        .spacing(8.0)
        .cross(CrossAlign::Center),
    ));
    parts.push(divider().color_raw(line_color(&active_theme())).into());
    parts.push(statement(&setup.address, setup.examples));
    parts.push(
        row([
            small_switch(
                "Also send example rows of tables",
                setup.examples,
                move |on| {
                    examples.assistant.setup.update(|setup| setup.examples = on);
                },
            ),
            expanded(small("Also send example rows of tables")).into(),
        ])
        .spacing(8.0)
        .cross(CrossAlign::Center)
        .into(),
    );
    column(parts).spacing(9.0).cross(CrossAlign::Stretch).into()
}
