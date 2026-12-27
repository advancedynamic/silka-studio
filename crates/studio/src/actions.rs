//! What happens when somebody uses a component: the Actions tab.
//!
//! Every event shows its actions as sentences. Actions that need nothing or
//! only one choice can be added here; those with values of their own come with
//! an editor, which takes the place of [`add_menu`] and the row in [`event`].

use std::rc::Rc;

use silka::core::signals::Runtime;
use silka::core::view::pad;
use silka::prelude::*;
use silka::widgets::menu::{item, MenuEntry};
use silka::widgets::ToastTone;
use studio_model::catalog;
use studio_model::document::{Node, NodeId, PageId, Project};
use studio_model::editor::{Edit, PageSettings};
use studio_model::{describe, Action, Step, Tone, Value};

use crate::commands::Command;
use crate::kit::*;
use crate::studio::Studio;

/// The commands of this panel, shown in every menu.
pub const COMMANDS: &[Command] = &[];

/// What the actions and the formula fields remembers between frames, reached as `studio.actions`. Nothing yet:
/// signals and caches of this module go here, not in [`crate::studio`].
pub struct ActionsState {}

impl ActionsState {
    pub fn new(_rt: &Runtime) -> Self {
        Self {}
    }
}

/// Whose event it is.
#[derive(Debug, Clone, PartialEq)]
pub enum Owner {
    Node {
        page: PageId,
        node: NodeId,
    },
    /// `on_open`.
    Page(PageId),
}

impl Studio {
    pub fn actions_of(&self, owner: &Owner, event: &str) -> Vec<Action> {
        self.peek(|project| match owner {
            Owner::Page(page) => project.page(page).map(|page| page.on_open.clone()),
            Owner::Node { node, .. } => project
                .node(node)
                .and_then(|(_, node)| node.events.get(event).cloned()),
        })
        .flatten()
        .unwrap_or_default()
    }

    /// Replaces the actions of an event, as one step to undo.
    pub fn set_actions(&self, owner: &Owner, event: &str, actions: Vec<Action>) {
        self.finish_typing();
        match owner {
            Owner::Page(page) => {
                let settings = self.peek(|p| p.page(page).map(PageSettings::of)).flatten();
                if let Some(mut settings) = settings {
                    settings.on_open = actions;
                    self.edit(Edit::UpdatePage {
                        page: page.clone(),
                        settings,
                    });
                }
            }
            Owner::Node { page, node } => {
                self.edit(Edit::SetEvent {
                    page: page.clone(),
                    node: node.clone(),
                    event: event.to_string(),
                    actions,
                });
            }
        }
    }
}

/// The whole tab. A component of its own, so it can keep state.
pub fn actions(cx: &BuildCtx) -> View {
    let studio: Studio = cx.expect_env();
    let nodes = studio.selected_nodes();
    let [node] = nodes.as_slice() else {
        return nothing(
            "Several components selected",
            "Select one of them to say what it does.",
        );
    };
    let page = studio.page.peek();
    let is_page = studio.peek_page(|_, page| page.root.id == node.id) == Some(true);
    let owner = if is_page {
        Owner::Page(page)
    } else {
        Owner::Node {
            page,
            node: node.id.clone(),
        }
    };
    let events: Vec<(&str, &str)> = if is_page {
        vec![("on_open", "When the page opens")]
    } else {
        catalog::component(&node.kind)
            .map(|spec| spec.events.iter().map(|e| (e.key, e.title)).collect())
            .unwrap_or_default()
    };
    if events.is_empty() {
        return nothing(
            "This only shows something",
            "It has no actions. A button, a link or a table row can do something when it is \
             clicked.",
        );
    }
    stretched(
        events
            .into_iter()
            .map(|(key, title)| section(&studio, title, event(&studio, &owner, key, title))),
    )
}

/// The actions of one event, with a way to add one.
fn event(studio: &Studio, owner: &Owner, key: &'static str, title: &str) -> Vec<View> {
    let list = Rc::new(studio.actions_of(owner, key));
    let change = {
        let (studio, owner, list) = (studio.clone(), owner.clone(), list.clone());
        Rc::new(move |f: &dyn Fn(&mut Vec<Action>)| {
            let mut new = (*list).clone();
            f(&mut new);
            studio.set_actions(&owner, key, new);
        })
    };
    let mut rows: Vec<View> = Vec::new();
    for (i, action) in list.iter().enumerate() {
        let words = studio
            .peek(|project| describe(action, project))
            .unwrap_or_default();
        let (up, remove) = (change.clone(), change.clone());
        rows.push(
            row([
                View::from(expanded(pad(
                    edges(3.0, 0.0, 3.0, 0.0),
                    text(&words).size(13.0).text_color(ColorToken::Label),
                ))),
                icon_tool(
                    small_icon(IconName::ChevronUp).size_raw(12.0),
                    &format!("Do this sooner: {words}"),
                    i > 0,
                )
                .on_press(move |_| up(&|list| list.swap(i, i - 1)))
                .into(),
                icon_tool(
                    small_icon(IconName::Minus).size_raw(12.0),
                    &format!("Remove: {words}"),
                    true,
                )
                .on_press(move |_| {
                    remove(&|list| {
                        list.remove(i);
                    });
                })
                .into(),
            ])
            .cross(CrossAlign::Start)
            .into(),
        );
    }
    if rows.is_empty() {
        rows.push(faint("Nothing yet").into());
    }
    let (s, add) = (studio.clone(), change);
    rows.push(
        popup_button(
            studio,
            &format!("Add an action: {title}"),
            body("Add an action"),
            "",
            move || add_menu(&s),
            {
                let studio = studio.clone();
                move |id: &str| match step_of(id) {
                    Some(step) => add(&|list| list.push(step.clone().into())),
                    None => studio.say(ToastTone::Warning, "This action is not there."),
                }
            },
        )
        .into(),
    );
    rows
}

/// The actions that can be chosen from a menu alone. The id says all there is
/// to know, see [`step_of`].
fn add_menu(studio: &Studio) -> Vec<MenuEntry> {
    let list = |title: &str, kind: &str, choices: Vec<(String, String)>| -> MenuEntry {
        let any = !choices.is_empty();
        let entries: Vec<MenuEntry> = choices
            .into_iter()
            .map(|(id, title)| item(format!("{kind}:{id}"), title).into())
            .collect();
        let entry = item(kind, title).enabled(any);
        if any {
            entry.submenu(entries).into()
        } else {
            entry.into()
        }
    };
    let dialogs = |project: &Project| {
        let mut found = Vec::new();
        if let Some(page) = project.page(&studio.page.peek()) {
            page.root.walk(&mut |node: &Node| {
                if node.kind == "dialog" {
                    found.push((node.id.clone(), crate::studio::node_title(node)));
                }
            });
        }
        found
    };
    studio
        .peek(|project| {
            let pages = project.pages.iter();
            let dialogs = dialogs(project);
            let has_dialog = !dialogs.is_empty();
            let sources = project.sources.iter();
            vec![
                list(
                    "Go to a page",
                    "page",
                    pages.map(|p| (p.id.clone(), p.name.clone())).collect(),
                ),
                item("back", "Go back").into(),
                item("message", "Show a message").into(),
                list("Open a dialog", "dialog", dialogs),
                item("close", "Close the dialog").enabled(has_dialog).into(),
                list(
                    "Load data again",
                    "refresh",
                    sources.map(|s| (s.name.clone(), s.name.clone())).collect(),
                ),
                item("check", "Check the inputs").into(),
                item("clear", "Clear the inputs").into(),
            ]
        })
        .unwrap_or_default()
}

fn step_of(id: &str) -> Option<Step> {
    let (kind, what) = id.split_once(':').unwrap_or((id, ""));
    Some(match kind {
        "page" => Step::GoToPage { page: what.into() },
        "back" => Step::GoBack,
        "message" => Step::ShowMessage {
            text: Value::text("Done"),
            tone: Tone::Success,
        },
        "dialog" => Step::OpenDialog {
            dialog: what.into(),
        },
        "close" => Step::CloseDialog { dialog: None },
        "refresh" => Step::Refresh {
            source: what.into(),
        },
        "check" => Step::ValidateForm { form: None },
        "clear" => Step::ClearForm { form: None },
        _ => return None,
    })
}
