//! What happens when somebody uses a component: the Actions tab.
//!
//! Every event shows its actions as cards that read as sentences. An open card
//! has the fields of its action, and the lists of actions inside it. The parts:
//! [`cards`] the lists and moving things around, [`chooser`] the list of
//! actions to add, [`fields`] what can be filled in.

mod cards;
mod chooser;
mod fields;

use std::rc::Rc;

use silka::core::signals::{Runtime, Signal};
use silka::core::view::pad;
use silka::prelude::*;
use studio_model::catalog;
use studio_model::document::{NodeId, PageId};
use studio_model::editor::{Edit, PageSettings};
use studio_model::Action;

use crate::commands::Command;
use crate::formula_field::conditions::Conditions;
use crate::formula_field::Helper;
use crate::kit::*;
use crate::studio::Studio;

/// The commands of this panel, shown in every menu.
pub const COMMANDS: &[Command] = &[];

/// What the actions and the formula fields remember between frames, reached as
/// `studio.actions`.
pub struct ActionsState {
    /// The suggestions that are open.
    pub(crate) helper: Signal<Option<Helper>>,
    /// The condition that is being chosen, with the name of its field.
    pub(crate) conditions: Signal<Option<(String, Conditions)>>,
    /// The card that is open; the ones around it are open too.
    open: Signal<Option<(Spot, Path)>>,
    /// The list an action is being added to, and the line the arrows are on.
    adding: Signal<Option<(Spot, Path, usize)>>,
    /// What the list of actions is searched for.
    search: Signal<String>,
    /// Actions that were copied, for this event or another one.
    copied: Signal<Rc<Vec<Action>>>,
    /// Where a card that is dragged would land.
    landing: Signal<Option<(Spot, Path)>>,
}

impl ActionsState {
    pub fn new(rt: &Runtime) -> Self {
        Self {
            helper: rt.signal(None),
            conditions: rt.signal(None),
            open: rt.signal(None),
            adding: rt.signal(None),
            search: rt.signal(String::new()),
            copied: rt.signal(Rc::default()),
            landing: rt.signal(None),
        }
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

/// One event of one component or page.
#[derive(Debug, Clone, PartialEq)]
pub struct Spot {
    pub owner: Owner,
    pub event: String,
}

/// Where an action is: its number, then which list inside it, the number in
/// there, and so on. With an even length it is a list, otherwise an action.
pub type Path = Vec<usize>;

/// The lists inside an action, as they are counted in a [`Path`].
pub const THEN: usize = 0;
pub const OTHERWISE: usize = 1;
pub const ON_ERROR: usize = 2;

fn inner(action: &Action, which: usize) -> Option<&Vec<Action>> {
    match which {
        ON_ERROR => Some(&action.on_error),
        _ => action.step.lists().get(which).copied(),
    }
}

/// The list at a path.
pub fn list_at<'a>(actions: &'a [Action], path: &[usize]) -> Option<&'a [Action]> {
    match path {
        [] => Some(actions),
        [index, which, rest @ ..] => list_at(inner(actions.get(*index)?, *which)?, rest),
        _ => None,
    }
}

pub fn action_at<'a>(actions: &'a [Action], path: &[usize]) -> Option<&'a Action> {
    let (last, list) = path.split_last()?;
    list_at(actions, list)?.get(*last)
}

pub fn list_mut<'a>(actions: &'a mut Vec<Action>, path: &[usize]) -> Option<&'a mut Vec<Action>> {
    match path {
        [] => Some(actions),
        [index, which, rest @ ..] => {
            let action = actions.get_mut(*index)?;
            let list = match *which {
                ON_ERROR => &mut action.on_error,
                which => action.step.lists_mut().into_iter().nth(which)?,
            };
            list_mut(list, rest)
        }
        _ => None,
    }
}

/// Takes an action out and puts it before the one at `to`, both counted as they
/// were. `None` when `to` is inside the action itself.
pub fn moved(actions: &[Action], from: &[usize], to: &[usize]) -> Option<(Vec<Action>, Path)> {
    if to.starts_with(from) && to.len() > from.len() {
        return None;
    }
    let mut new = actions.to_vec();
    let (at, list) = from.split_last()?;
    let action = action_at(actions, from)?.clone();
    list_mut(&mut new, list)?.remove(*at);
    // Behind the hole everything is one place earlier.
    let mut to = to.to_vec();
    if to.len() > list.len() && to[..list.len()] == *list && to[list.len()] > *at {
        to[list.len()] -= 1;
    }
    let (at, list) = to.split_last()?;
    let list = list_mut(&mut new, list)?;
    list.insert((*at).min(list.len()), action);
    Some((new, to))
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
        if let Some(edit) = self.actions_edit(owner, event, actions) {
            self.edit(edit);
        }
    }

    /// The change that gives an event these actions.
    fn actions_edit(&self, owner: &Owner, event: &str, actions: Vec<Action>) -> Option<Edit> {
        Some(match owner {
            Owner::Page(page) => {
                let mut settings = self
                    .peek(|p| p.page(page).map(PageSettings::of))
                    .flatten()?;
                settings.on_open = actions;
                Edit::UpdatePage {
                    page: page.clone(),
                    settings,
                }
            }
            Owner::Node { page, node } => Edit::SetEvent {
                page: page.clone(),
                node: node.clone(),
                event: event.to_string(),
                actions,
            },
        })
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
    if is_page {
        let is_first = studio.peek(|p| p.start_page == page) == Some(true);
        let spot = Spot {
            owner: Owner::Page(page),
            event: "on_open".into(),
        };
        let mut parts = vec![section(
            &studio,
            "When the page opens",
            cards::event(&studio, &spot, "When the page opens", false),
        )];
        if is_first {
            parts.push(
                pad(
                    edges(8.0, EDGE, 8.0, EDGE),
                    small(
                        "This is the first page, so this also happens when the application \
                         starts.",
                    ),
                )
                .into(),
            );
        }
        return stretched(parts);
    }
    let events = catalog::component(&node.kind).map_or(&[][..], |spec| spec.events);
    if events.is_empty() {
        return nothing(
            "This only shows something",
            "It has no actions. A button, a link or a table row can do something when it is \
             clicked.",
        );
    }
    stretched(events.iter().map(|event| {
        let spot = Spot {
            owner: Owner::Node {
                page: page.clone(),
                node: node.id.clone(),
            },
            event: event.key.into(),
        };
        section(
            &studio,
            event.title,
            cards::event(&studio, &spot, event.title, event.gives_item),
        )
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use studio_model::{Formula, Step, Value};

    fn say(text: &str) -> Action {
        Step::ShowMessage {
            text: Value::text(text),
            tone: studio_model::Tone::Info,
        }
        .into()
    }

    fn list() -> Vec<Action> {
        vec![
            say("a"),
            Action::new(Step::If {
                when: Formula::new("true"),
                then: vec![say("b"), say("c")],
                otherwise: Vec::new(),
            })
            .or_else(vec![say("d")]),
            say("e"),
        ]
    }

    #[test]
    fn actions_are_found_inside_others() {
        let list = list();
        assert_eq!(action_at(&list, &[1, THEN, 1]), Some(&say("c")));
        assert_eq!(action_at(&list, &[1, ON_ERROR, 0]), Some(&say("d")));
        assert_eq!(list_at(&list, &[1, OTHERWISE]), Some(&[][..]));
        assert_eq!(action_at(&list, &[0, THEN, 0]), None);
    }

    #[test]
    fn a_moved_action_keeps_its_place_in_the_count() {
        let list = list();
        let (new, at) = moved(&list, &[0], &[1, THEN, 1]).unwrap();
        assert_eq!(at, [0, THEN, 1]);
        assert_eq!(action_at(&new, &at), Some(&say("a")));
        assert_eq!(new.len(), 2);
        let (new, at) = moved(&list, &[0], &[3]).unwrap();
        assert_eq!((at.as_slice(), &new[2]), (&[2][..], &say("a")));
        let (new, at) = moved(&list, &[1, THEN, 1], &[0]).unwrap();
        assert_eq!((at.as_slice(), &new[0]), (&[0][..], &say("c")));
        assert_eq!(moved(&list, &[1], &[1, THEN, 0]), None, "not into itself");
        assert_eq!(moved(&list, &[1], &[1]).unwrap().0, list);
    }
}
