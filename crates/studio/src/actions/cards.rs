//! The cards of an event: sentences that open, and can be put in another order,
//! copied and moved to another event.

use std::rc::Rc;

use silka::core::input::{KeyCode, KeyEvent, Modifiers, NamedKey};
use silka::core::view::{pad, tagged};
use silka::prelude::*;
use silka::widgets::menu::{item, separator, MenuEntry};
use studio_model::action::MAX_ACTION_DEPTH;
use studio_model::{describe, Action, Step};

use super::{
    action_at, chooser, fields, inner, list_at, list_mut, moved, Path, Spot, ON_ERROR, OTHERWISE,
    THEN,
};
use crate::area::area;
use crate::formula_field::{listen, FormulaPlace};
use crate::kit::*;
use crate::studio::Studio;

/// A card that is dragged.
struct Carry {
    spot: Spot,
    path: Path,
}

/// What a card needs to know about where it is.
#[derive(Clone)]
pub(super) struct At {
    pub studio: Studio,
    pub spot: Spot,
    pub place: FormulaPlace,
    /// The start of the names of all fields and buttons of the event.
    pub title: String,
}

impl At {
    pub fn all(&self) -> Vec<Action> {
        self.studio.actions_of(&self.spot.owner, &self.spot.event)
    }

    pub fn put(&self, actions: Vec<Action>) {
        self.studio
            .set_actions(&self.spot.owner, &self.spot.event, actions);
    }

    fn change_list(&self, path: &[usize], change: impl FnOnce(&mut Vec<Action>)) {
        let mut all = self.all();
        if let Some(list) = list_mut(&mut all, path) {
            change(list);
            self.put(all);
        }
    }

    fn open(&self, path: Option<Path>) {
        let state = &self.studio.actions;
        state.adding.set_if_changed(None);
        state.conditions.set_if_changed(None);
        state.helper.set_if_changed(None);
        state
            .open
            .set_if_changed(path.map(|path| (self.spot.clone(), path)));
    }

    fn tag(&self, path: &[usize]) -> String {
        format!("action {} {path:?}", self.spot.event)
    }

    /// Adds at the end of a list and opens what was added.
    pub fn add(&self, list: &[usize], new: Vec<Action>) {
        let Some(first) = new.first().cloned() else {
            return;
        };
        let mut path = list.to_vec();
        self.change_list(list, |list| {
            path.push(list.len());
            list.extend(new);
        });
        // The change can be refused, and then there is nothing to open.
        if action_at(&self.all(), &path) == Some(&first) {
            self.studio.focus_on(self.tag(&path));
            self.open(Some(path));
        } else {
            self.open(None);
        }
    }

    fn remove(&self, path: &[usize]) {
        let Some((index, list)) = path.split_last() else {
            return;
        };
        let up = (list.len() >= 2).then(|| list[..list.len() - 1].to_vec());
        self.change_list(list, |list| {
            list.remove(*index);
        });
        self.open(up);
        let left = list_at(&self.all(), list).map_or(0, <[Action]>::len);
        if left > 0 {
            let mut next = list.to_vec();
            next.push((*index).min(left - 1));
            self.studio.focus_on(self.tag(&next));
        }
    }

    fn step(&self, path: &[usize], down: bool) {
        let Some((index, list)) = path.split_last() else {
            return;
        };
        let count = list_at(&self.all(), list).map_or(0, <[Action]>::len);
        let to = match down {
            true if index + 1 < count => index + 1,
            false if *index > 0 => index - 1,
            _ => return,
        };
        self.change_list(list, |list| list.swap(*index, to));
        let mut path = list.to_vec();
        path.push(to);
        self.studio.focus_on(self.tag(&path));
        let open = &self.studio.actions.open;
        if open.peek_with(|o| o.as_ref().is_some_and(|(spot, _)| *spot == self.spot)) {
            self.open(Some(path));
        }
    }

    fn copy(&self, actions: Vec<Action>) {
        self.studio.actions.copied.set(Rc::new(actions));
    }

    /// Puts a card that was dragged before the one at `to`.
    fn drop(&self, carry: &Carry, to: &[usize]) {
        if carry.spot == self.spot {
            if let Some((new, path)) = moved(&self.all(), &carry.path, to) {
                self.put(new);
                self.open(None);
                self.studio.focus_on(self.tag(&path));
            }
            return;
        }
        let from = At {
            spot: carry.spot.clone(),
            ..self.clone()
        };
        let mut old = from.all();
        let mut new = self.all();
        let Some(action) = action_at(&old, &carry.path).cloned() else {
            return;
        };
        let Some((index, list)) = carry.path.split_last() else {
            return;
        };
        if let Some(list) = list_mut(&mut old, list) {
            list.remove(*index);
        }
        let Some((at, list)) = to.split_last() else {
            return;
        };
        let Some(list) = list_mut(&mut new, list) else {
            return;
        };
        list.insert((*at).min(list.len()), action);
        // One step to undo, so that nothing is lost in between.
        let edits = [(&from.spot, old), (&self.spot, new)]
            .into_iter()
            .filter_map(|(spot, actions)| {
                self.studio.actions_edit(&spot.owner, &spot.event, actions)
            })
            .collect::<Vec<_>>();
        self.studio.edit_all("Move an action", edits);
        self.open(None);
    }
}

/// The actions of one event.
pub(super) fn event(studio: &Studio, spot: &Spot, title: &str, gives_item: bool) -> Vec<View> {
    let (page, node) = match &spot.owner {
        super::Owner::Page(page) => (page.clone(), None),
        super::Owner::Node { page, node } => (page.clone(), Some(node.clone())),
    };
    let at = At {
        studio: studio.clone(),
        spot: spot.clone(),
        place: FormulaPlace {
            page: Some(page),
            node,
            per_row: gives_item,
            in_action: true,
            in_request: false,
        },
        title: title.into(),
    };
    let all = at.all();
    vec![list(&at, &all, Vec::new(), &all, title)]
}

/// A list of actions with a way to add one. `title` says which list it is.
pub(super) fn list(at: &At, all: &[Action], path: Path, actions: &[Action], title: &str) -> View {
    let mut rows: Vec<View> = Vec::new();
    for (i, action) in actions.iter().enumerate() {
        let mut own = path.clone();
        own.push(i);
        rows.push(card(at, all, own, action, actions.len()));
    }
    let depth = path.len() / 2 + 1;
    if depth <= MAX_ACTION_DEPTH {
        rows.push(add_line(at, path, actions, title));
    }
    column(rows).spacing(4.0).cross(CrossAlign::Stretch).into()
}

fn landing_line(on: bool) -> View {
    let t = active_theme();
    let color = if on { t.color.accent } else { invisible() };
    high(2.0, divider().thickness_raw(2.0).color_raw(color))
}

fn card(at: &At, all: &[Action], path: Path, action: &Action, count: usize) -> View {
    let t = active_theme();
    let studio = &at.studio;
    let index = path.last().copied().unwrap_or_default();
    let is_open = studio.actions.open.with(|open| {
        open.as_ref()
            .is_some_and(|(spot, open)| *spot == at.spot && open.starts_with(&path))
    });
    let sentence = studio
        .peek(|project| describe(action, project))
        .unwrap_or_default();
    let missing = studio
        .peek(|project| fields::missing(project, action))
        .flatten();

    // -- the line that is always there
    let ink = if missing.is_some() && !is_open {
        t.color.destructive
    } else {
        t.color.label
    };
    let words: View = if is_open {
        strong(action.step.title()).into()
    } else {
        text(&sentence).size(13.0).text_color_raw(ink).into()
    };
    let arrow = small_icon(if is_open {
        IconName::ChevronDown
    } else {
        IconName::ChevronRight
    });
    let toggle = {
        let (at, path) = (at.clone(), path.clone());
        area(
            sentence.clone(),
            row([
                View::from(expanded(pad(edges(4.0, 0.0, 4.0, 4.0), words))),
                pad(
                    edges(6.0, 3.0, 0.0, 0.0),
                    arrow.size_raw(11.0).color_raw(pale_ink(&t)),
                )
                .into(),
            ])
            .cross(CrossAlign::Start),
        )
        .expanded(is_open)
        .radius(4.0)
        .on_press(move |_| {
            let up = (path.len() > 2).then(|| path[..path.len() - 2].to_vec());
            at.open(if is_open { up } else { Some(path.clone()) });
        })
    };
    let grip = drag_source(
        &studio.drag,
        DragItem::new(Carry {
            spot: at.spot.clone(),
            path: path.clone(),
        })
        .label(sentence.clone()),
        sized(
            20.0,
            FIELD,
            center(small(format!("{}", index + 1)).text_color_raw(soft_ink(&t))),
        ),
    );
    let menu = {
        let (at, path, one) = (at.clone(), path.clone(), action.clone());
        icon_tool(
            small_icon(IconName::Ellipsis).size_raw(12.0),
            &format!("More for: {sentence}"),
            true,
        )
        .on_down()
        .on_press(move |press| {
            let entries: Vec<MenuEntry> = vec![
                item("up", "Do this sooner").enabled(index > 0).into(),
                item("down", "Do this later")
                    .enabled(index + 1 < count)
                    .into(),
                separator(),
                item("copy", "Copy").into(),
                item("twice", "Duplicate").into(),
                separator(),
                item("remove", "Remove").into(),
            ];
            let (at, path, one) = (at.clone(), path.clone(), one.clone());
            at.studio
                .clone()
                .popup_under(press.rect, entries, move |id| match id {
                    "up" => at.step(&path, false),
                    "down" => at.step(&path, true),
                    "copy" => at.copy(vec![one.clone()]),
                    "twice" => at.change_list(&path[..path.len() - 1], |list| {
                        list.insert(index + 1, one.clone());
                    }),
                    _ => at.remove(&path),
                });
        })
    };
    let line = tagged(
        at.tag(&path),
        row([View::from(expanded(toggle))]).cross(CrossAlign::Start),
    );
    let head = row([View::from(grip), expanded(line).into(), menu.into()])
        .spacing(2.0)
        .cross(CrossAlign::Start);

    // -- what is in it
    let mut parts = vec![View::from(head)];
    if is_open {
        let mut inside = fields::fields(at, &path, action);
        if let Some(missing) = missing {
            inside.push(problem_text(missing).into());
        }
        inside.extend(lists(at, all, &path, action));
        parts.push(
            column(inside)
                .spacing(5.0)
                .cross(CrossAlign::Stretch)
                .padding(edges(3.0, 4.0, 4.0, 4.0))
                .into(),
        );
    }
    let fill = match t.appearance {
        Appearance::Light => silka::paint::Color::WHITE,
        Appearance::Dark => silka::paint::Color::hex(0x303034),
    };
    let inside = pad(edges(2.0, 2.0, 2.0, 2.0), stretched(parts));
    let boxed = stack([crate::area::filled(inside)])
        .background(fill)
        .border(1.0, line_color(&t))
        .corners(t.corners(6.0));

    let keys = {
        let (at, path, one) = (at.clone(), path.clone(), action.clone());
        move |key: &KeyEvent| {
            // Not while somebody types in a field of the card.
            if at.studio.typing_text.get() {
                return false;
            }
            match &key.code {
                KeyCode::Named(NamedKey::ArrowUp) if key.modifiers.is_exactly(Modifiers::ALT) => {
                    at.step(&path, false);
                }
                KeyCode::Named(NamedKey::ArrowDown) if key.modifiers.is_exactly(Modifiers::ALT) => {
                    at.step(&path, true);
                }
                KeyCode::Named(NamedKey::Delete | NamedKey::Backspace) => at.remove(&path),
                KeyCode::Character('c') if key.modifiers.is_exactly(Modifiers::COMMAND) => {
                    at.copy(vec![one.clone()]);
                }
                _ => return false,
            }
            true
        }
    };
    let landing = studio.actions.landing;
    let here = landing.with(|l| l.as_ref() == Some(&(at.spot.clone(), path.clone())));
    let target = {
        let (at, path) = (at.clone(), path.clone());
        drop_target::<Carry>(listen(boxed, keys)).on_drag(move |e| {
            let mut to = path.clone();
            if e.local.y > FIELD / 2.0 {
                if let Some(last) = to.last_mut() {
                    *last += 1;
                }
            }
            let fits = !(e.payload.spot == at.spot && to.starts_with(&e.payload.path));
            match e.phase {
                DropPhase::Enter | DropPhase::Move => {
                    landing.set_if_changed(fits.then(|| (at.spot.clone(), to)));
                }
                DropPhase::Leave => {
                    landing.set_if_changed(None);
                }
                DropPhase::Drop => {
                    landing.set_if_changed(None);
                    if fits {
                        at.drop(&e.payload, &to);
                    }
                }
            }
        })
    };
    stretched([landing_line(here), target.into()])
}

/// The lists inside an open card.
fn lists(at: &At, all: &[Action], path: &Path, action: &Action) -> Vec<View> {
    let mut parts = Vec::new();
    let mut nested = |which: usize, title: String| {
        let Some(actions) = inner(action, which) else {
            return;
        };
        let mut own = path.clone();
        own.push(which);
        parts.push(pad(edges(5.0, 0.0, 0.0, 0.0), small(&title).font_semibold()).into());
        parts.push(list(at, all, own, actions, &title));
    };
    match &action.step {
        Step::If { .. } => {
            nested(THEN, "If so".into());
            nested(OTHERWISE, "If not".into());
        }
        Step::Confirm {
            confirm_label,
            cancel_label,
            ..
        } => {
            nested(THEN, format!("After “{confirm_label}”"));
            nested(OTHERWISE, format!("After “{cancel_label}”"));
        }
        _ => {}
    }
    if fields::can_fail(&action.step) || !action.on_error.is_empty() {
        nested(ON_ERROR, "If it fails".into());
        if action.on_error.is_empty() {
            parts.push(small("Without an action here, the reason is shown in a message.").into());
        }
    }
    parts
}

/// The end of a list: adding, pasting, and a place to drop a card.
fn add_line(at: &At, path: Path, actions: &[Action], title: &str) -> View {
    let state = &at.studio.actions;
    let is_open = state.adding.with(|adding| {
        adding
            .as_ref()
            .is_some_and(|(spot, own, _)| *spot == at.spot && *own == path)
    });
    let copied = state.copied.get();
    let label = if title == at.title {
        format!("Add an action: {title}")
    } else {
        format!("Add an action: {}, {title}", at.title)
    };
    let add = {
        let (at, path) = (at.clone(), path.clone());
        word_button("Add an action", label)
            .expanded(is_open)
            .on_press(move |_| {
                let state = &at.studio.actions;
                state.search.set(String::new());
                if is_open {
                    state.adding.set(None);
                } else {
                    state.adding.set(Some((at.spot.clone(), path.clone(), 0)));
                    at.studio.focus_on(chooser::TAG);
                }
            })
    };
    let mut buttons = vec![View::from(add)];
    if !copied.is_empty() {
        let (at, path, copied) = (at.clone(), path.clone(), copied.clone());
        let words = if copied.len() == 1 {
            "Paste".to_string()
        } else {
            format!("Paste {}", copied.len())
        };
        buttons.push(
            push(&words, true)
                .on_press(move |_| at.add(&path, copied.to_vec()))
                .into(),
        );
    }
    if actions.len() > 1 {
        let (at, all) = (at.clone(), actions.to_vec());
        buttons.push(
            push("Copy all", true)
                .on_press(move |_| at.copy(all.clone()))
                .into(),
        );
    }
    let mut parts = vec![row(buttons).spacing(6.0).into()];
    if is_open {
        parts.push(chooser::chooser(at, &path));
    }
    let mut end = path;
    end.push(actions.len());
    let landing = state.landing;
    let here = landing.with(|l| l.as_ref() == Some(&(at.spot.clone(), end.clone())));
    let at = at.clone();
    let target = drop_target::<Carry>(stretched(parts)).on_drag(move |e| {
        let fits = !(e.payload.spot == at.spot && end.starts_with(&e.payload.path));
        match e.phase {
            DropPhase::Enter | DropPhase::Move => {
                landing.set_if_changed(fits.then(|| (at.spot.clone(), end.clone())));
            }
            DropPhase::Leave => {
                landing.set_if_changed(None);
            }
            DropPhase::Drop => {
                landing.set_if_changed(None);
                if fits {
                    at.drop(&e.payload, &end);
                }
            }
        }
    });
    stretched([landing_line(here), target.into()])
}

/// A button with a word on it and a longer name for a screen reader.
fn word_button(words: &str, name: String) -> crate::area::Area {
    let t = active_theme();
    let fill = match t.appearance {
        Appearance::Light => silka::paint::Color::WHITE,
        Appearance::Dark => silka::paint::Color::hex(0x3A3A3E),
    };
    let inside = pad(edges(0.0, 10.0, 0.0, 10.0), body(words));
    area(name, high(FIELD, align_start(inside)))
        .colors(fill, t.color.surface_hover, t.color.surface_pressed)
        .border(line_color(&t))
}
