//! The one menu that can hang anywhere: under a button, or at the pointer.
//!
//! There is a single one because only one can be open, and because a menu has
//! to be drawn above everything else, not inside the panel that opened it.

use std::rc::Rc;

use silka::core::input::{KeyCode, KeyEvent, NamedKey};
use silka::paint::{Point, Rect};
use silka::widgets::menu::{menu, MenuEntry, MenuIntent, MenuModel, MenuState};
use silka::widgets::overlay::{Anchor, OverlayBuilder};

use crate::studio::Studio;

type Pick = Rc<dyn Fn(&str)>;

#[derive(Clone, Default)]
pub struct Popup {
    pub state: MenuState,
    entries: Vec<MenuEntry>,
    min_width: f32,
    pick: Option<Pick>,
}

impl Popup {
    pub fn is_open(&self) -> bool {
        self.state.is_open()
    }
}

impl Studio {
    /// Opens a menu under `rect`.
    pub fn popup_under(&self, rect: Rect, entries: Vec<MenuEntry>, pick: impl Fn(&str) + 'static) {
        self.open_popup(Anchor::Rect(rect), rect.size.width, entries, pick);
    }

    /// Opens a menu at the pointer.
    pub fn popup_at(&self, at: Point, entries: Vec<MenuEntry>, pick: impl Fn(&str) + 'static) {
        self.open_popup(Anchor::Point(at), 0.0, entries, pick);
    }

    fn open_popup(
        &self,
        anchor: Anchor,
        min_width: f32,
        entries: Vec<MenuEntry>,
        pick: impl Fn(&str) + 'static,
    ) {
        let model = MenuModel::new(entries.clone());
        let mut state = MenuState::new();
        state.apply(MenuIntent::Open(anchor), &model);
        self.popup.set(Popup {
            state,
            entries,
            min_width,
            pick: Some(Rc::new(pick)),
        });
    }

    fn popup_intent(&self, intent: MenuIntent) {
        self.popup.update(|p| {
            let model = MenuModel::new(p.entries.clone());
            p.state.apply(intent, &model);
        });
    }

    fn popup_pick(&self, id: &str) {
        let pick = self.popup.peek_with(|p| p.pick.clone());
        self.popup_intent(MenuIntent::Close);
        if let Some(pick) = pick {
            pick(id);
        }
    }

    pub(crate) fn popup_key(&self, key: &KeyEvent) -> bool {
        let state = self.popup.peek_with(|p| p.state.clone());
        if !state.is_open() {
            return false;
        }
        let KeyCode::Named(named) = &key.code else {
            return true;
        };
        match named {
            NamedKey::ArrowDown => self.popup_intent(MenuIntent::Move(1)),
            NamedKey::ArrowUp => self.popup_intent(MenuIntent::Move(-1)),
            NamedKey::Home => self.popup_intent(MenuIntent::First),
            NamedKey::End => self.popup_intent(MenuIntent::Last),
            NamedKey::ArrowRight => self.popup_intent(MenuIntent::Descend),
            NamedKey::ArrowLeft if state.depth() > 0 => {
                self.popup_intent(MenuIntent::CloseLevel);
            }
            NamedKey::Escape => self.popup_intent(MenuIntent::CloseLevel),
            NamedKey::Tab => self.popup_intent(MenuIntent::Close),
            NamedKey::Enter | NamedKey::Space => {
                let Some(index) = state.highlight else {
                    return true;
                };
                let depth = state.depth();
                let model = MenuModel::new(self.popup.peek_with(|p| p.entries.clone()));
                match state.activated(&model, depth, index) {
                    Some(item) => {
                        let id = item.id().to_string();
                        self.popup_pick(&id);
                    }
                    None => self.popup_intent(MenuIntent::Activate { depth, index }),
                }
            }
            _ => {}
        }
        true
    }

    /// The panels of the open menu, for the layer above the window.
    pub(crate) fn popup_overlays(&self) -> Vec<OverlayBuilder> {
        let popup = self.popup.get();
        let (moved, picked) = (self.clone(), self.clone());
        menu(popup.entries)
            .label("Menu")
            .state(popup.state)
            .min_width(popup.min_width)
            .on_intent(move |intent| moved.popup_intent(intent))
            .on_activate(move |id| picked.popup_pick(id))
            .key("popup")
            .overlays()
    }
}
