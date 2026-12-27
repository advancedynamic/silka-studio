//! The pages of the application.

use std::rc::Rc;

use silka::core::input::{KeyCode, KeyEvent, NamedKey};
use silka::core::view::pad;
use silka::prelude::*;
use silka::widgets::menu::{item, separator};
use studio_model::check::{check, Problem};
use studio_model::document::{Page, PageId, Project};
use studio_model::editor::{Edit, Editor, PageSettings, ProjectSettings};
use studio_model::paths;

use crate::dialogs::Dialog;
use crate::icons::{kind_icon, named, tool_icon, Tool};
use crate::kit::*;
use crate::rows::{row_list, Landing, Over, RowList, RowSpec};
use crate::studio::{Carried, LeftTab, Studio};

/// How many places stop working without this page.
fn uses_of(project: &Project, page: &PageId) -> usize {
    let mut without = Editor::new(project.clone());
    let edit = Edit::RemovePage { page: page.clone() };
    if without.apply(edit).is_err() {
        return 0;
    }
    let before = check(project);
    let is_new = |p: &&Problem| !before.contains(p);
    check(without.project()).iter().filter(is_new).count()
}

impl Studio {
    pub fn add_page(&self) {
        let page = self.peek(|project| {
            let taken = |name: &str| project.pages.iter().any(|p| p.name == name);
            let name = std::iter::once("New page".to_string())
                .chain((2..).map(|n| format!("New page {n}")))
                .find(|name| !taken(name))
                .unwrap_or_default();
            Page::new(paths::page_id_from(&name), name)
        });
        let Some(page) = page else { return };
        let id = page.id.clone();
        self.finish_typing();
        let at = self.peek_page(|project, now| project.pages.iter().position(|p| p.id == now.id));
        let added = self.edit(Edit::AddPage {
            page,
            index: at.flatten().map(|i| i + 1),
        });
        if added.is_some() {
            self.open_page(&id);
            self.start_rename_page(&id);
        }
    }

    pub fn duplicate_page(&self, page: &PageId) {
        self.finish_typing();
        self.edit(Edit::DuplicatePage { page: page.clone() });
    }

    pub fn start_rename_page(&self, page: &PageId) {
        self.open_left(LeftTab::Pages);
        self.renaming
            .set(Some((page.clone(), self.page_name(page))));
        self.focus_on("rename");
    }

    pub(crate) fn change_page(&self, page: &PageId, change: impl FnOnce(&mut PageSettings)) {
        let Some(mut settings) = self.peek(|p| p.page(page).map(PageSettings::of)).flatten() else {
            return;
        };
        change(&mut settings);
        self.finish_typing();
        self.edit(Edit::UpdatePage {
            page: page.clone(),
            settings,
        });
    }

    pub fn rename_page(&self, page: &PageId, name: &str) {
        if name.is_empty() {
            return;
        }
        self.change_page(page, |s| s.name = name.to_string());
    }

    pub fn make_start_page(&self, page: &PageId) {
        if let Some(mut settings) = self.peek(ProjectSettings::of) {
            settings.start_page.clone_from(page);
            self.finish_typing();
            self.edit(Edit::UpdateProject {
                settings: Box::new(settings),
            });
        }
    }

    /// Deletes a page. One that is used somewhere asks first.
    pub fn ask_delete_page(&self, page: &PageId) {
        let uses = self.peek(|p| uses_of(p, page)).unwrap_or(0);
        if uses == 0 {
            self.delete_page(page);
        } else {
            self.dialog.set(Some(Dialog::DeletePage {
                page: page.clone(),
                name: self.page_name(page),
                uses,
            }));
        }
    }

    pub fn delete_page(&self, page: &PageId) {
        self.finish_typing();
        self.edit(Edit::RemovePage { page: page.clone() });
    }

    fn page_menu(&self, page: &PageId, at: silka::paint::Point) {
        let Some((in_menu, is_start, last)) = self
            .peek(|p| {
                let own = p.page(page)?;
                Some((own.in_menu, p.start_page == *page, p.pages.len() == 1))
            })
            .flatten()
        else {
            return;
        };
        self.open_page(page);
        let entries = vec![
            item("rename", "Rename").into(),
            item("duplicate", "Duplicate").into(),
            separator(),
            item("menu", "Show in the menu").checkbox(in_menu).into(),
            item("start", "Start page")
                .checkbox(is_start)
                .enabled(!is_start)
                .into(),
            separator(),
            item("delete", "Delete").enabled(!last).into(),
        ];
        let (studio, page) = (self.clone(), page.clone());
        self.popup_at(at, entries, move |id| match id {
            "rename" => studio.start_rename_page(&page),
            "duplicate" => studio.duplicate_page(&page),
            "menu" => studio.change_page(&page, |s| s.in_menu = !s.in_menu),
            "start" => studio.make_start_page(&page),
            _ => studio.ask_delete_page(&page),
        });
    }

    fn pages_key(&self, key: &KeyEvent) -> bool {
        if key.modifiers.is_empty() {
            let page = self.page.peek();
            let go = |by: isize| {
                let next = self.peek(|p| {
                    let at = p.pages.iter().position(|x| x.id == page)?;
                    let to = at.checked_add_signed(by)?;
                    p.pages.get(to).map(|x| x.id.clone())
                });
                if let Some(next) = next.flatten() {
                    self.open_page(&next);
                }
            };
            match &key.code {
                KeyCode::Named(NamedKey::ArrowDown) => go(1),
                KeyCode::Named(NamedKey::ArrowUp) => go(-1),
                KeyCode::Named(NamedKey::Enter | NamedKey::Function(2)) => {
                    self.start_rename_page(&page);
                }
                KeyCode::Named(NamedKey::Delete | NamedKey::Backspace) => {
                    if self.peek(|p| p.pages.len() > 1) == Some(true) {
                        self.ask_delete_page(&page);
                    }
                }
                _ => return false,
            }
            return true;
        }
        self.run_key(key, false)
    }

    /// The new place of a page that is dragged over a row, counted with the
    /// page still in its old place.
    fn page_place(over: Over) -> usize {
        over.row + usize::from(over.part >= 0.5)
    }
}

pub fn pages(cx: &BuildCtx) -> View {
    let studio: Studio = cx.expect_env();
    let shown = studio.page.get();
    let rows = studio
        .read(|project| {
            project
                .pages
                .iter()
                .map(|page| {
                    let mut marks = Vec::new();
                    if !page.in_menu {
                        marks.push((tool_icon(Tool::Hidden), "Not in the menu"));
                    }
                    if page.needs_sign_in {
                        marks.push((small_icon(IconName::User), "Only after signing in"));
                    }
                    RowSpec {
                        id: page.id.clone(),
                        depth: 0,
                        open: None,
                        picture: page
                            .icon
                            .as_deref()
                            .and_then(named)
                            .map_or_else(|| kind_icon("page"), small_icon),
                        title: page.name.clone(),
                        detail: if project.start_page == page.id {
                            "Start page".into()
                        } else {
                            String::new()
                        },
                        marks,
                        selected: page.id == shown,
                        faded: !page.in_menu,
                    }
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    let s = || studio.clone();
    let (press, open, menu, key, carry, drop) = (s(), s(), s(), s(), s(), s());
    let list = row_list(
        &studio,
        RowList {
            tag: "pages",
            label: "Pages",
            rows,
            on_press: Rc::new(move |id, _| press.open_page(&id.to_string())),
            on_open: Rc::new(move |id, ()| open.start_rename_page(&id.to_string())),
            on_toggle: Rc::new(|_, ()| {}),
            on_menu: Rc::new(move |id, at| menu.page_menu(&id.to_string(), at)),
            on_hover: Rc::new(|_| {}),
            on_key: Rc::new(move |k| key.pages_key(k)),
            carry: Rc::new(move |id| {
                let id = id.to_string();
                let name = carry.page_name(&id);
                Some(DragItem::new(Carried::Page(id)).label(name))
            }),
            aim: Rc::new(|what, over| {
                matches!(what, Carried::Page(_)).then(|| Landing::Before {
                    row: Studio::page_place(over),
                    depth: 0,
                })
            }),
            on_drop: Rc::new(move |what, over| {
                if let Carried::Page(page) = what {
                    drop.finish_typing();
                    drop.edit(Edit::MovePage {
                        page: page.clone(),
                        index: Studio::page_place(over),
                    });
                }
            }),
        },
    );
    let add = studio.clone();
    stretched([
        panel_title(
            "Pages",
            [icon_tool(small_icon(IconName::Plus), "New page", true)
                .on_press(move |_| add.add_page())
                .into()],
        ),
        expanded(scroll_view(pad(edges(0.0, 0.0, 12.0, 0.0), list)).focusable(false)).into(),
    ])
}
