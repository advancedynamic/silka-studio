//! A single formula from a description, for every field that takes one.

use silka::core::view::tagged;
use silka::paint::Insets;
use silka::prelude::*;
use studio_assistant::{write_formula, Cancel, FormulaAsk, WrittenFormula};
use studio_model::Project;

use super::panel::main_push;
use super::setup::statement;
use crate::dialogs::Dialog;
use crate::formula_field::{Apply, FormulaPlace};
use crate::kit::*;
use crate::studio::Studio;

/// What a field gives to have its formula written.
#[derive(Clone)]
pub struct FormulaWish {
    pub place: FormulaPlace,
    /// What stands in the field now.
    pub current: String,
    /// It decides something, so it has to give yes or no.
    pub yes_or_no: bool,
    /// Gets the formula, without `=` in front, when the user takes it.
    pub apply: Apply,
}

/// The open dialog.
#[derive(Clone)]
pub(crate) struct Work {
    wish: FormulaWish,
    words: String,
    state: State,
    number: u64,
    stop: Cancel,
}

#[derive(Clone)]
enum State {
    Asking,
    Busy,
    Done(WrittenFormula),
    Bad(String),
}

impl Studio {
    /// Opens the dialog in which the user says what a formula has to give.
    pub fn ask_formula(&self, wish: FormulaWish) {
        self.assistant.formula.set(Some(Work {
            wish,
            words: String::new(),
            state: State::Asking,
            number: 0,
            stop: Cancel::new(),
        }));
        self.dialog.set(Some(Dialog::Formula));
        self.focus_on("dialog");
    }

    fn change_formula(&self, change: impl FnOnce(&mut Work)) {
        self.assistant.formula.update(|work| {
            if let Some(work) = work {
                change(work);
            }
        });
    }

    fn write_it(&self) {
        let Some(work) = self.assistant.formula.peek() else {
            return;
        };
        let service = self.assistant.service.peek();
        if work.words.trim().is_empty() || matches!(work.state, State::Busy) || !service.is_ready()
        {
            return;
        }
        // The button said so, and what is sent stands above it.
        if !service.is_agreed() {
            self.change_service(|service| service.agreed = service.address.clone());
        }
        let (Some(project), Some(tasks)) = (self.peek(Project::clone), self.tasks.get()) else {
            return;
        };
        let ask = FormulaAsk {
            request: work.words.clone(),
            current: work.wish.current.clone(),
            names: work.wish.place.names(self),
            yes_or_no: work.wish.yes_or_no,
        };
        let (number, stop) = (work.number + 1, Cancel::new());
        let own = stop.clone();
        self.change_formula(|work| {
            work.state = State::Busy;
            work.number = number;
            work.stop = own;
        });
        let way = self.way();
        let studio = self.clone();
        tasks.spawn_blocking(
            move |_| {
                let service = way.service()?;
                write_formula(&service, &project, &ask, &stop).map_err(|error| error.to_string())
            },
            move |result: Result<WrittenFormula, String>| {
                studio.change_formula(|work| {
                    if work.number == number {
                        work.state = match result {
                            Ok(written) => State::Done(written),
                            Err(why) => State::Bad(why),
                        };
                    }
                });
            },
        );
    }

    /// Whether there is one to take.
    pub(crate) fn has_formula(&self) -> bool {
        self.assistant.formula.with(|work| {
            work.as_ref()
                .is_some_and(|work| matches!(work.state, State::Done(_)))
        })
    }

    pub(crate) fn close_formula(&self) {
        if let Some(work) = self.assistant.formula.peek() {
            work.stop.cancel();
        }
        self.assistant.formula.set(None);
        self.close_dialog();
    }

    pub(crate) fn take_formula(&self) {
        let Some(work) = self.assistant.formula.peek() else {
            return;
        };
        let State::Done(written) = &work.state else {
            return;
        };
        match (work.wish.apply)(&written.formula) {
            Ok(()) => {
                self.assistant.formula.set(None);
                self.close_dialog();
            }
            Err(why) => self.change_formula(|work| work.state = State::Bad(why)),
        }
    }
}

pub(crate) fn formula_dialog(cx: &BuildCtx) -> View {
    let studio: Studio = cx.expect_env();
    let service = studio.assistant.service.get();
    let Some(work) = studio.assistant.formula.get() else {
        return gap(0.0, 0.0);
    };
    if !service.is_ready() {
        let set_up = studio.clone();
        return column([
            View::from(small(
                "The assistant can write it, once you have chosen a service.",
            )),
            row([View::from(
                push("Choose a service…", true).on_press(move |_| set_up.set_up_assistant()),
            )])
            .into(),
        ])
        .spacing(10.0)
        .cross(CrossAlign::Stretch)
        .into();
    }
    let (typing, send, press, stop) = (
        studio.clone(),
        studio.clone(),
        studio.clone(),
        work.stop.clone(),
    );
    let mut parts = vec![tagged(
        "dialog",
        text_area(work.words.clone())
            .key("wish")
            .label("What the formula has to give")
            .placeholder("Such as: the total of all orders that are not paid yet")
            .placeholder_color_raw(pale_ink(&active_theme()))
            .rows(3)
            .padding(Insets::symmetric(8.0, 5.0))
            .corners(active_theme().corners(6.0))
            .on_change(move |text| {
                let text = text.to_string();
                typing.change_formula(|work| work.words = text);
            })
            .on_submit(move |_| send.write_it()),
    )];
    match &work.state {
        State::Asking => {}
        State::Busy => parts.push(small("Writing it…").into()),
        State::Bad(why) => parts.push(problem_text(why).into()),
        State::Done(written) => {
            let t = active_theme();
            parts.push(
                column([
                    View::from(
                        text(format!("= {}", written.formula))
                            .size(13.0)
                            .text_color(ColorToken::Label),
                    ),
                    small(&written.explanation).into(),
                ])
                .spacing(4.0)
                .cross(CrossAlign::Stretch)
                .padding(Insets::all(10.0))
                .background(t.color.surface)
                .corners(t.corners(6.0))
                .border(1.0, line_color(&t))
                .into(),
            );
        }
    }
    if !service.is_agreed() {
        parts.push(statement(&service.address, service.examples));
    }
    let done = matches!(work.state, State::Done(_));
    let has_words = !work.words.trim().is_empty();
    let again = if done { "Write it again" } else { "Write it" };
    let button = if matches!(work.state, State::Busy) {
        let studio = studio.clone();
        View::from(push("Stop", true).on_press(move |_| {
            stop.cancel();
            studio.change_formula(|work| {
                work.number += 1;
                work.state = State::Asking;
            });
        }))
    } else if done {
        push(again, has_words)
            .on_press(move |_| press.write_it())
            .into()
    } else {
        main_push(again, has_words)
            .on_press(move |_| press.write_it())
            .into()
    };
    parts.push(row([button]).into());
    column(parts)
        .spacing(10.0)
        .cross(CrossAlign::Stretch)
        .into()
}
