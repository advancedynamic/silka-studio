//! What is drawn above the page: dialogs, questions, popups and messages.

use std::rc::Rc;

use silka::core::signals::untracked;
use silka::core::view::{fixed, item, pad};
use silka::paint::Insets;
use silka::prelude::*;
use silka::theme::ControlToken;
use silka::widgets::overlay::{overlay, Barrier, Dismiss, OverlayBuilder, Placement};

use super::look::label_text;
use super::{stacked, text_of, truthy};
use crate::parts::{Part, Sheet};
use crate::session::{InputKey, MissingSecret, Place, Session};

/// The open list, menu or calendar of a component. There is one at a time.
#[derive(Clone)]
pub(crate) struct Popup {
    key: InputKey,
    build: Rc<dyn Fn() -> Vec<OverlayBuilder>>,
}

impl Popup {
    pub fn new(key: InputKey, build: impl Fn() -> Vec<OverlayBuilder> + 'static) -> Self {
        Self {
            key,
            build: Rc::new(build),
        }
    }
}

impl Session {
    /// Called while a component with an open popup is built.
    pub(super) fn show_popup(&self, popup: Popup) {
        let there = self
            .0
            .popup
            .peek_with(|now| now.as_ref().is_some_and(|now| now.key == popup.key));
        if !there {
            self.0.popup.set(Some(popup));
        }
    }
}

/// The content of a window with everything that can lie above it. Popups are
/// above dialogs, because a dialog can have a dropdown.
pub(crate) fn layers(session: &Session, content: impl Fn() -> View + 'static) -> View {
    let part = |name: &str, draw: fn(&Session) -> View| {
        let session = session.clone();
        component(name.to_string(), move |_| draw(&session))
    };
    let dialogs = {
        let session = session.clone();
        // The page is inside this layer: a dialog switches off what is behind
        // it, for the keyboard and for a screen reader, too.
        component("dialogs", move |_| dialog_layer(&session, content()))
    };
    stack([
        dialogs,
        part("popups", popup_layer),
        part("messages", message_layer),
        part("loader", crate::app::loader),
    ])
    .expand()
    .into()
}

fn nothing() -> View {
    fixed(0.0, 0.0).into()
}

fn popup_layer(session: &Session) -> View {
    let mut layer = overlay_layer(nothing());
    if let Some(popup) = session.0.popup.get() {
        for panel in (popup.build)() {
            layer = layer.overlay(panel);
        }
    }
    layer.into()
}

fn message_layer(session: &Session) -> View {
    let state = session.0.toasts;
    let messages = toasts(state.items()).on_dismiss(move |id| {
        state.dismiss(id);
    });
    overlay_layer(nothing()).overlay(messages).into()
}

fn dialog_layer(session: &Session, content: View) -> View {
    let mut layer = overlay_layer(content);
    let page = session.current_page();
    let loaded = session.project();
    if let Some(page) = loaded.project.page(&page) {
        let sheet = session.sheet(page);
        // The one that was opened last is in front.
        let open = session.0.dialogs.get();
        let mut dialogs: Vec<&Rc<Part>> = sheet.dialogs().collect();
        dialogs.sort_by_key(|part| open.iter().position(|id| *id == part.id));
        for part in dialogs {
            let is_open = open.contains(&part.id);
            layer = layer.overlay(dialog_of(session, &sheet, part, is_open));
        }
    }
    let questions = session.0.questions.get();
    if let Some(question) = questions.first() {
        let answer = |yes: bool| {
            let (session, answer) = (session.clone(), question.answer.clone());
            move || {
                // Both buttons and the Escape key end up here; the first counts.
                let Some(answer) = answer.borrow_mut().take() else {
                    return;
                };
                session.0.questions.update(|all| {
                    if !all.is_empty() {
                        all.remove(0);
                    }
                });
                session.0.hops.set(0);
                answer(yes);
            }
        };
        let ask = alert(&question.title)
            .open(true)
            .cancel(&question.cancel, answer(false))
            .on_dismiss(answer(false));
        let ask = if question.text.is_empty() {
            ask
        } else {
            ask.message(&question.text)
        };
        let ask = if question.danger {
            ask.destructive(&question.confirm, answer(true))
        } else {
            ask.confirm(&question.confirm, answer(true))
        };
        layer = layer.overlay(ask);
    }
    layer.into()
}

fn width_of(session: &Session, part: &Part, place: &Place) -> f32 {
    match text_of(session, part, place, "size").as_str() {
        "sm" => 360.0,
        "lg" => 720.0,
        _ => 480.0,
    }
}

fn dialog_of(session: &Session, sheet: &Rc<Sheet>, part: &Rc<Part>, open: bool) -> OverlayBuilder {
    let place = Place::of(sheet.clone());
    let read = || {
        (
            text_of(session, part, &place, "title"),
            text_of(session, part, &place, "description"),
            width_of(session, part, &place),
            truthy(session, part, &place, "dismissible"),
        )
    };
    // A closed one is there to fade out. It must not follow the values in its
    // title, because that would build the page again.
    let (title, description, width, dismissible) = if open { read() } else { untracked(read) };
    let content = {
        let (session, part, place) = (session.clone(), part.clone(), place.clone());
        component(format!("content {}", part.id), move |_| {
            if !open {
                return nothing();
            }
            let (session, part, place) = (session.clone(), part.clone(), place.clone());
            component("fields", move |_| dialog_content(&session, &part, &place))
        })
    };
    let dismiss = if dismissible {
        Dismiss::ALL
    } else {
        Dismiss::NONE
    };
    let mut view = dialog(title)
        .key(part.id.clone())
        .open(open)
        .width(width)
        .content(content)
        .dismiss(dismiss);
    if !description.is_empty() {
        view = view.message(description);
    }
    let (session, sheet, id) = (session.clone(), sheet.clone(), part.id.clone());
    view.on_dismiss(move || {
        session.0.hops.set(0);
        if let Err(failure) = session.close_dialog(&sheet, &id) {
            session.say(failure.message, studio_model::Tone::Error);
        }
    })
    .into()
}

/// The components of a dialog. Many fields scroll in a low window.
fn dialog_content(session: &Session, part: &Rc<Part>, place: &Place) -> View {
    let content = stacked(
        session,
        part,
        place,
        silka::core::tree::Axis::Vertical,
        false,
    );
    super::dressed(&part.layout, content)
}

/// A page on the canvas, with the dialog that is being edited above it.
pub(super) fn on_canvas(session: &Session, place: &Place, page: View) -> View {
    let panel = component("dialog on the canvas", {
        let (session, place) = (session.clone(), place.clone());
        move |_| {
            let revealed = session.0.revealed.get();
            let path = revealed.map(|id| place.sheet.path(&id)).unwrap_or_default();
            let mut layer = overlay_layer(nothing());
            if let Some(part) = path.iter().find(|part| part.kind == "dialog") {
                let (session, place) = (session.clone(), place.clone());
                let dialog = part.clone();
                let panel = component(format!("panel {}", part.id), move |_| {
                    canvas_dialog(&session, &dialog, &place)
                });
                layer = layer.overlay(
                    // Not a real dialog: it would take the keyboard away from
                    // the Studio.
                    overlay(panel)
                        .key(part.id.clone())
                        .open(true)
                        .barrier(Barrier::None)
                        .backdrop(active_theme().color.scrim)
                        .placement(Placement::center())
                        .dismiss(Dismiss::NONE)
                        .decorative(),
                );
            }
            layer.into()
        }
    });
    crate::frame::covered(page, panel)
}

fn canvas_dialog(session: &Session, part: &Rc<Part>, place: &Place) -> View {
    let t = active_theme();
    let title = text_of(session, part, place, "title");
    let description = text_of(session, part, place, "description");
    let mut parts: Vec<View> = Vec::new();
    if !title.is_empty() {
        parts.push(label_text(&title, FontToken::Headline, ColorToken::Label));
    }
    if !description.is_empty() {
        parts.push(label_text(
            &description,
            FontToken::Body,
            ColorToken::SecondaryLabel,
        ));
    }
    parts.push(dialog_content(session, part, place));
    let width = width_of(session, part, place);
    let panel = pad(
        Insets::all(t.space(5.0)),
        column(parts)
            .cross(CrossAlign::Stretch)
            .spacing(t.space(3.0)),
    )
    .background(t.color.surface_elevated)
    .corners(t.corners_of(RadiusToken::Xl))
    .border(1.0, t.color.separator)
    .shadow(t.shadow.xl);
    design_node(
        part.id.as_str(),
        constrained(BoxConstraints::new(0.0, width, 0.0, f32::INFINITY), panel),
    )
}

/// The first window of an application that needs keys nobody entered yet.
pub(crate) fn secrets_view(session: &Session, missing: &[MissingSecret]) -> View {
    let t = active_theme();
    let typed = silka::core::signals::use_signal(|| vec![String::new(); missing.len()]);
    let height = t.control_of(ControlToken::Md);
    let control = |view: View| -> View {
        constrained(
            BoxConstraints::new(0.0, f32::INFINITY, height, height),
            view,
        )
        .into()
    };
    let save = {
        let (session, missing) = (session.clone(), missing.to_vec());
        Rc::new(move || {
            let values = typed.peek();
            if values.iter().any(|value| value.trim().is_empty()) {
                return;
            }
            for (secret, value) in missing.iter().zip(values) {
                session.keep_secret(secret, value.trim().to_string());
            }
            session.0.missing.set(Vec::new());
        })
    };
    let ready = typed.with(|all| all.iter().all(|value| !value.trim().is_empty()));
    let mut parts: Vec<View> = vec![column([
        label_text("Before you start", FontToken::Title3, ColorToken::Label),
        label_text(
            "This application needs what is below. It is kept in the keychain of this computer \
             and is sent only to the service or database it belongs to.",
            FontToken::Callout,
            ColorToken::SecondaryLabel,
        ),
    ])
    .spacing(t.space(1.0))
    .into()];
    for (index, secret) in missing.iter().enumerate() {
        let submit = save.clone();
        parts.push(
            column([
                silka::widgets::form::label(&secret.name)
                    .announce(false)
                    .into(),
                control(
                    text_field(typed.with(|all| all.get(index).cloned().unwrap_or_default()))
                        .key(format!("secret {index}"))
                        .label(&secret.name)
                        .masked(!secret.is_user)
                        .min_height(height)
                        .on_change(move |text| {
                            typed.update(|all| {
                                if let Some(value) = all.get_mut(index) {
                                    *value = text.into();
                                }
                            });
                        })
                        .on_submit(move |_| submit())
                        .into(),
                ),
                label_text(
                    &format!("For “{}”, {}", secret.source, secret.origin),
                    FontToken::Footnote,
                    ColorToken::SecondaryLabel,
                ),
            ])
            .cross(CrossAlign::Stretch)
            .spacing(t.space(1.5))
            .into(),
        );
    }
    parts.push(
        row([control(
            button("Continue")
                .disabled(!ready)
                .on_press(move || save())
                .into(),
        )])
        .main(MainAlign::End)
        .into(),
    );
    let panel = card([column(parts)
        .cross(CrossAlign::Stretch)
        .spacing(t.space(4.0))])
    .padding_raw(Insets::all(t.space(6.0)));
    let panel = constrained(BoxConstraints::new(0.0, 420.0, 0.0, f32::INFINITY), panel);
    scroll_view(
        column([View::from(item(panel).shrink(1.0))])
            .main(MainAlign::Center)
            .cross(CrossAlign::Center)
            .padding(Insets::all(t.space(6.0))),
    )
    .fill_viewport()
    .into()
}

/// Tells people how to go on, in the middle of the window.
pub(crate) fn message_view(symbol: IconName, title: &str, message: &str) -> View {
    let t = active_theme();
    let content = column([
        icon(symbol)
            .size_raw(40.0)
            .decorative()
            .color(ColorToken::SecondaryLabel)
            .into(),
        label_text(title, FontToken::Title3, ColorToken::Label),
        label_text(message, FontToken::Callout, ColorToken::SecondaryLabel),
    ])
    .cross(CrossAlign::Center)
    .spacing(t.space(3.0));
    center(pad(
        Insets::all(t.space(8.0)),
        constrained(BoxConstraints::new(0.0, 440.0, 0.0, f32::INFINITY), content),
    ))
    .into()
}
