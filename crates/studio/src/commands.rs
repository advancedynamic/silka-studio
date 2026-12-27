//! Every command of the Studio, once. The menu bar, the toolbar, the context
//! menus, the shortcuts and the command palette all read this list.

use silka::core::input::{KeyCode, KeyEvent, Modifiers, NamedKey};
use silka::platform;
use silka::widgets::menu::{self, MenuEntry};
use silka::widgets::ToastTone;
use studio_model::document::PageId;
use studio_model::editor::Edit;

use crate::dialogs::Dialog;
use crate::files::Next;
use crate::studio::{BottomTab, LeftTab, RightTab, Studio, MAX_ZOOM, MIN_ZOOM};
use crate::{actions, assistant, build_dialog, data, git, preview};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    File,
    Edit,
    Arrange,
    Page,
    Data,
    Run,
    View,
}

impl Section {
    pub const ALL: [Self; 7] = [
        Self::File,
        Self::Edit,
        Self::Arrange,
        Self::Page,
        Self::Data,
        Self::Run,
        Self::View,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::File => "File",
            Self::Edit => "Edit",
            Self::Arrange => "Arrange",
            Self::Page => "Page",
            Self::Data => "Data",
            Self::Run => "Run",
            Self::View => "View",
        }
    }
}

/// Where a shortcut works.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Everywhere,
    /// Only while the canvas or the layers have the keyboard, because the key
    /// means something else in a text field.
    Page,
}

type Keys = (Modifiers, KeyCode);

pub struct Command {
    pub id: &'static str,
    pub title: &'static str,
    pub section: Section,
    pub keys: Option<Keys>,
    pub scope: Scope,
    /// A line above it in a menu.
    pub first: bool,
    enabled: fn(&Studio) -> bool,
    run: fn(&Studio),
}

pub(crate) const CMD: Modifiers = Modifiers::COMMAND;
pub(crate) const CMD_SHIFT: Modifiers = CMD.union(Modifiers::SHIFT);
pub(crate) const CMD_ALT: Modifiers = CMD.union(Modifiers::ALT);

pub(crate) const fn on(keys: Modifiers, c: char) -> Option<Keys> {
    Some((keys, KeyCode::Character(c)))
}

pub(crate) const fn named(keys: Modifiers, key: NamedKey) -> Option<Keys> {
    Some((keys, KeyCode::Named(key)))
}

pub(crate) const fn command(
    section: Section,
    id: &'static str,
    title: &'static str,
    keys: Option<Keys>,
    enabled: fn(&Studio) -> bool,
    run: fn(&Studio),
) -> Command {
    Command {
        id,
        title,
        section,
        keys,
        scope: Scope::Everywhere,
        first: false,
        enabled,
        run,
    }
}

impl Command {
    const fn on_page(mut self) -> Self {
        self.scope = Scope::Page;
        self
    }

    pub(crate) const fn first(mut self) -> Self {
        self.first = true;
        self
    }

    pub fn is_enabled(&self, studio: &Studio) -> bool {
        (self.enabled)(studio)
    }

    /// The title, with what it is about when that helps.
    pub fn label(&self, studio: &Studio) -> String {
        let step = match self.id {
            "edit.undo" => studio.undo_label(),
            "edit.redo" => studio.redo_label(),
            _ => None,
        };
        match step {
            Some(step) => format!("{}: {step}", self.title),
            None => self.title.to_string(),
        }
    }

    pub fn menu_shortcut(&self) -> Option<menu::Shortcut> {
        self.keys.clone().map(|(m, k)| menu::shortcut(m, k))
    }
}

fn always(_: &Studio) -> bool {
    true
}

pub(crate) fn is_open(s: &Studio) -> bool {
    s.folder.peek_with(Option::is_some)
}

fn is_changed(s: &Studio) -> bool {
    s.peek_dirty()
}

fn has_selection(s: &Studio) -> bool {
    !s.selected_roots().is_empty()
}

fn has_one(s: &Studio) -> bool {
    s.selected_roots().len() == 1
}

fn has_pages(s: &Studio) -> bool {
    s.peek(|p| p.pages.len() > 1) == Some(true)
}

fn can_unwrap(s: &Studio) -> bool {
    let nodes = s.selected_roots();
    let [node] = nodes.as_slice() else {
        return false;
    };
    let edit = Edit::UnwrapNode {
        page: s.page.peek(),
        node: node.clone(),
    };
    s.with_editor(|e| e.can_apply(edit).is_ok()) == Some(true)
}

fn step_page(s: &Studio, by: isize) {
    let page = s.peek_page(|project, page| {
        let count = project.pages.len() as isize;
        let at = project.pages.iter().position(|p| p.id == page.id)? as isize;
        Some(
            project.pages[(at + by).rem_euclid(count) as usize]
                .id
                .clone(),
        )
    });
    if let Some(page) = page.flatten() {
        s.open_page(&page);
    }
}

const ZOOMS: [f32; 9] = [0.25, 0.33, 0.5, 0.67, 0.75, 1.0, 1.25, 1.5, 2.0];

use Section as S;

/// The commands of the window itself. The parts with a module of their own
/// have theirs there; [`all`] has everything.
static COMMANDS: &[Command] = &[
    command(
        S::File,
        "file.new",
        "New project…",
        on(CMD, 'n'),
        always,
        |s| {
            s.ask_new("blank");
        },
    ),
    command(
        S::File,
        "file.open",
        "Open a project…",
        on(CMD, 'o'),
        always,
        Studio::ask_open,
    ),
    command(
        S::File,
        "file.save",
        "Save",
        on(CMD, 's'),
        is_changed,
        |s| {
            s.save();
        },
    )
    .first(),
    command(
        S::File,
        "file.save_as",
        "Save a copy as…",
        on(CMD_SHIFT, 's'),
        is_open,
        Studio::ask_save_as,
    ),
    command(
        S::File,
        "file.reveal",
        "Show the project folder",
        None,
        is_open,
        |s| {
            let done = s
                .folder
                .peek()
                .map(|folder| platform::share::reveal(&folder));
            if let Some(Err(error)) = done {
                s.say(
                    ToastTone::Error,
                    format!("The folder cannot be shown: {error}"),
                );
            }
        },
    )
    .first(),
    command(
        S::File,
        "file.settings",
        "Project settings…",
        on(CMD, ','),
        is_open,
        |s| {
            s.dialog.set(Some(Dialog::Project));
        },
    ),
    command(
        S::File,
        "file.languages",
        "Languages and translations…",
        None,
        is_open,
        Studio::ask_languages,
    ),
    command(
        S::File,
        "file.close",
        "Close the project",
        on(CMD_SHIFT, 'w'),
        is_open,
        |s| {
            s.leave(Next::Start);
        },
    ),
    command(
        S::Edit,
        "edit.undo",
        "Undo",
        on(CMD, 'z'),
        |s| s.undo_label().is_some(),
        Studio::undo,
    ),
    command(
        S::Edit,
        "edit.redo",
        "Redo",
        on(CMD_SHIFT, 'z'),
        |s| s.redo_label().is_some(),
        Studio::redo,
    ),
    command(
        S::Edit,
        "edit.cut",
        "Cut",
        on(CMD, 'x'),
        has_selection,
        Studio::cut,
    )
    .first(),
    command(
        S::Edit,
        "edit.copy",
        "Copy",
        on(CMD, 'c'),
        has_selection,
        Studio::copy,
    ),
    command(
        S::Edit,
        "edit.paste",
        "Paste",
        on(CMD, 'v'),
        |s| is_open(s) && s.can_paste(),
        Studio::paste,
    ),
    command(
        S::Edit,
        "edit.duplicate",
        "Duplicate",
        on(CMD, 'd'),
        has_selection,
        Studio::duplicate,
    ),
    command(
        S::Edit,
        "edit.delete",
        "Delete",
        named(Modifiers::NONE, NamedKey::Delete),
        has_selection,
        |s| s.delete("Delete"),
    )
    .on_page(),
    command(
        S::Edit,
        "edit.rename",
        "Rename",
        named(Modifiers::NONE, NamedKey::Function(2)),
        has_one,
        |s| {
            if let Some(node) = s.selected_roots().pop() {
                s.start_rename_node(&node);
            }
        },
    )
    .first(),
    command(
        S::Edit,
        "edit.select_all",
        "Select all",
        on(CMD, 'a'),
        |s| s.peek_page(|_, page| !page.root.children.is_empty()) == Some(true),
        Studio::select_all,
    ),
    command(
        S::Arrange,
        "arrange.up",
        "Move up",
        named(Modifiers::ALT, NamedKey::ArrowUp),
        |s| s.can_nudge(false),
        |s| s.nudge(false),
    )
    .on_page(),
    command(
        S::Arrange,
        "arrange.down",
        "Move down",
        named(Modifiers::ALT, NamedKey::ArrowDown),
        |s| s.can_nudge(true),
        |s| s.nudge(true),
    )
    .on_page(),
    command(
        S::Arrange,
        "arrange.row",
        "Put in a row",
        on(CMD, 'g'),
        has_selection,
        |s| s.wrap("row"),
    )
    .first(),
    command(
        S::Arrange,
        "arrange.column",
        "Put in a column",
        on(CMD_ALT, 'g'),
        has_selection,
        |s| {
            s.wrap("column");
        },
    ),
    command(
        S::Arrange,
        "arrange.card",
        "Put in a card",
        None,
        has_selection,
        |s| s.wrap("card"),
    ),
    command(
        S::Arrange,
        "arrange.unwrap",
        "Take out of the container",
        on(CMD_SHIFT, 'g'),
        can_unwrap,
        Studio::unwrap,
    ),
    command(
        S::Page,
        "page.add",
        "New page",
        on(CMD_SHIFT, 'n'),
        is_open,
        Studio::add_page,
    ),
    command(
        S::Page,
        "page.duplicate",
        "Duplicate page",
        None,
        is_open,
        |s| s.duplicate_page(&s.page.peek()),
    ),
    command(S::Page, "page.rename", "Rename page", None, is_open, |s| {
        s.start_rename_page(&s.page.peek())
    }),
    command(
        S::Page,
        "page.start",
        "Make it the start page",
        None,
        |s| s.peek_page(|project, page| project.start_page != page.id) == Some(true),
        |s| s.make_start_page(&s.page.peek()),
    ),
    command(
        S::Page,
        "page.delete",
        "Delete page…",
        None,
        has_pages,
        |s| s.ask_delete_page(&s.page.peek()),
    ),
    command(
        S::Page,
        "page.next",
        "Next page",
        named(CMD_ALT, NamedKey::ArrowDown),
        has_pages,
        |s| step_page(s, 1),
    )
    .first(),
    command(
        S::Page,
        "page.previous",
        "Previous page",
        named(CMD_ALT, NamedKey::ArrowUp),
        has_pages,
        |s| {
            step_page(s, -1);
        },
    ),
    command(
        S::View,
        "view.commands",
        "Search commands…",
        on(CMD_SHIFT, 'p'),
        always,
        |s| {
            s.palette.set_open(true);
        },
    ),
    command(
        S::View,
        "view.components",
        "Components",
        on(CMD, '1'),
        is_open,
        |s| s.open_left(LeftTab::Components),
    )
    .first(),
    command(
        S::View,
        "view.layers",
        "Layers",
        on(CMD, '2'),
        is_open,
        |s| s.open_left(LeftTab::Layers),
    ),
    command(S::View, "view.pages", "Pages", on(CMD, '3'), is_open, |s| {
        s.open_left(LeftTab::Pages)
    }),
    command(
        S::View,
        "view.properties",
        "Properties",
        on(CMD, '4'),
        is_open,
        |s| s.open_right(RightTab::Properties),
    ),
    command(
        S::View,
        "view.actions",
        "Actions",
        on(CMD, '5'),
        is_open,
        |s| s.open_right(RightTab::Actions),
    ),
    command(S::View, "view.data", "Data", on(CMD, '6'), is_open, |s| {
        s.open_bottom(BottomTab::Data)
    }),
    command(
        S::View,
        "view.problems",
        "Problems",
        on(CMD, '7'),
        is_open,
        |s| s.open_bottom(BottomTab::Problems),
    ),
    command(
        S::View,
        "view.history",
        "History",
        on(CMD, '8'),
        is_open,
        |s| s.open_bottom(BottomTab::History),
    ),
    command(
        S::View,
        "view.left",
        "Show or hide the left side",
        on(CMD_ALT, '1'),
        is_open,
        |s| {
            s.change_settings(|p| p.left = !p.left);
        },
    )
    .first(),
    command(
        S::View,
        "view.right",
        "Show or hide the right side",
        on(CMD_ALT, '2'),
        is_open,
        |s| {
            s.change_settings(|p| p.right = !p.right);
        },
    ),
    command(
        S::View,
        "view.bottom",
        "Show or hide the lower side",
        on(CMD_ALT, '3'),
        is_open,
        |s| {
            s.change_settings(|p| p.bottom = !p.bottom);
        },
    ),
    command(
        S::View,
        "view.zoom_in",
        "Zoom in",
        on(CMD, '='),
        |s| is_open(s) && s.zoom.peek() < MAX_ZOOM,
        |s| {
            let now = s.zoom.peek();
            s.set_zoom(
                ZOOMS
                    .into_iter()
                    .find(|z| *z > now + 0.01)
                    .unwrap_or(MAX_ZOOM),
            );
        },
    )
    .first(),
    command(
        S::View,
        "view.zoom_out",
        "Zoom out",
        on(CMD, '-'),
        |s| is_open(s) && s.zoom.peek() > MIN_ZOOM,
        |s| {
            let now = s.zoom.peek();
            s.set_zoom(
                ZOOMS
                    .into_iter()
                    .rev()
                    .find(|z| *z < now - 0.01)
                    .unwrap_or(MIN_ZOOM),
            );
        },
    ),
    command(
        S::View,
        "view.actual_size",
        "Actual size",
        on(CMD, '0'),
        |s| is_open(s) && (s.fit.peek() || s.zoom.peek() != 1.0),
        |s| s.set_zoom(1.0),
    ),
    command(
        S::View,
        "view.fit",
        "Fit the page in the window",
        on(CMD, '9'),
        |s| is_open(s) && !s.fit.peek(),
        |s| s.fit.set(true),
    ),
    command(
        S::View,
        "view.look",
        "Light or dark window",
        None,
        always,
        Studio::toggle_look,
    )
    .first(),
];

/// All commands, in the order of the menus.
pub fn all() -> impl Iterator<Item = &'static Command> {
    [
        COMMANDS,
        preview::COMMANDS,
        build_dialog::COMMANDS,
        git::COMMANDS,
        actions::COMMANDS,
        data::COMMANDS,
        assistant::COMMANDS,
    ]
    .into_iter()
    .flatten()
}

pub fn find(id: &str) -> Option<&'static Command> {
    all().find(|c| c.id == id)
}

impl Studio {
    /// Runs a command, unless it cannot be used now. While a question is open
    /// nothing else can: the menu bar is not covered by it.
    pub fn run(&self, id: &str) -> bool {
        if self.dialog.peek_with(Option::is_some) {
            return false;
        }
        match find(id) {
            Some(command) if command.is_enabled(self) => {
                (command.run)(self);
                true
            }
            _ => false,
        }
    }

    /// Runs the command of a key. `page` says that the canvas or the layers
    /// have the keyboard.
    pub fn run_key(&self, key: &KeyEvent, page: bool) -> bool {
        // Backspace is the Delete key of a Mac.
        let code = if page && key.code.is(NamedKey::Backspace) {
            KeyCode::Named(NamedKey::Delete)
        } else {
            match key.code {
                KeyCode::Character(c) => KeyCode::Character(match c.to_ascii_lowercase() {
                    '+' => '=',
                    c => c,
                }),
                ref code => code.clone(),
            }
        };
        let command = all().find(|c| {
            (page || c.scope == Scope::Everywhere)
                && c.keys
                    .as_ref()
                    .is_some_and(|(m, k)| *k == code && key.modifiers.is_exactly(*m))
        });
        match command {
            // A shortcut that cannot be used now is still not a key for
            // something else.
            Some(command) => {
                self.run(command.id);
                true
            }
            None => false,
        }
    }

    /// Menu entries for commands; an empty id is a line.
    pub fn menu_of(&self, ids: &[&str]) -> Vec<MenuEntry> {
        ids.iter()
            .filter_map(|id| {
                if id.is_empty() {
                    return Some(menu::separator());
                }
                let command = find(id)?;
                let mut item =
                    menu::item(command.id, command.label(self)).enabled(command.is_enabled(self));
                if let Some(keys) = command.menu_shortcut() {
                    item = item.shortcut(keys);
                }
                Some(item.into())
            })
            .collect()
    }

    /// The menu of a component, for a right click.
    pub fn component_menu(&self) -> Vec<MenuEntry> {
        self.menu_of(&[
            "edit.cut",
            "edit.copy",
            "edit.paste",
            "edit.duplicate",
            "edit.delete",
            "",
            "edit.rename",
            "",
            "arrange.up",
            "arrange.down",
            "",
            "arrange.row",
            "arrange.column",
            "arrange.card",
            "arrange.unwrap",
        ])
    }

    /// All commands in one menu with a submenu per section, for windows
    /// without a menu bar.
    pub fn main_menu(&self) -> Vec<MenuEntry> {
        Section::ALL
            .into_iter()
            .map(|section| {
                let mut entries = Vec::new();
                for c in all().filter(|c| c.section == section) {
                    if c.first {
                        entries.push(menu::separator());
                    }
                    entries.extend(self.menu_of(&[c.id]));
                }
                menu::item(section.title(), section.title())
                    .submenu(entries)
                    .into()
            })
            .collect()
    }

    pub fn open_left(&self, tab: LeftTab) {
        self.left_tab.set_if_changed(tab);
        if !self.settings.peek_with(|s| s.left) {
            self.change_settings(|s| s.left = true);
        }
        self.focus_on(match tab {
            LeftTab::Components => "search",
            LeftTab::Layers => "layers",
            LeftTab::Pages => "pages",
        });
    }

    /// Shows a tab at the right with the keyboard in it.
    pub fn open_right(&self, tab: RightTab) {
        self.assistant.open.set_if_changed(None);
        self.right_tab.set_if_changed(tab);
        if !self.settings.peek_with(|s| s.right) {
            self.change_settings(|s| s.right = true);
        }
        self.focus_on("first field");
    }

    /// Shows a tab below the page, or puts it away when it is there already.
    pub fn open_bottom(&self, tab: BottomTab) {
        let there = self.settings.peek_with(|s| s.bottom);
        if there && self.bottom_tab.peek() == tab {
            self.change_settings(|s| s.bottom = false);
            return;
        }
        self.bottom_tab.set_if_changed(tab);
        if !there {
            self.change_settings(|s| s.bottom = true);
        }
        self.focus_on("bottom");
    }

    pub(crate) fn page_name(&self, id: &PageId) -> String {
        self.peek(|p| p.page(id).map(|page| page.name.clone()))
            .flatten()
            .unwrap_or_default()
    }
}

/// The Edit menu of the system has these itself.
fn of_the_system(c: &Command) -> bool {
    [
        "edit.undo",
        "edit.redo",
        "edit.cut",
        "edit.copy",
        "edit.paste",
        "edit.select_all",
    ]
    .contains(&c.id)
}

/// The menu bar of the system. The text commands of the Edit menu stay with
/// the system, because a text field needs them; the Studio hears the same keys.
pub fn menubar() -> platform::menu::MenuBar {
    let mut bar = platform::menu::menubar("Silka Studio");
    let at = bar
        .index_of_kind(platform::menu::MenuKind::Edit)
        .unwrap_or(1);
    let as_item = |c: &Command| {
        let mut item = platform::menu::item(c.id, c.title);
        // A key without Command would be taken from the text fields.
        if let Some((m, k)) = c.keys.clone().filter(|(m, _)| m.contains(CMD)) {
            item = item.shortcut(platform::menu::shortcut(m, k));
        }
        item
    };
    let mut edit = platform::menu::standard_edit_menu().separator();
    for c in all().filter(|c| c.section == Section::Edit && !of_the_system(c)) {
        edit = edit.item(as_item(c));
    }
    bar = bar.without_standard_edit_menu().menu_at(at, edit);
    let fill = |mut menu: platform::menu::Menu, section: Section| {
        for (i, c) in all().filter(|c| c.section == section).enumerate() {
            if c.first && i > 0 {
                menu = menu.separator();
            }
            menu = menu.item(as_item(c));
        }
        menu
    };
    let titled = |section: Section| fill(platform::menu::menu(section.title()), section);
    bar = bar.menu_at(at, titled(Section::File));
    for (i, section) in [
        Section::Arrange,
        Section::Page,
        Section::Data,
        Section::Run,
        Section::View,
    ]
    .into_iter()
    .enumerate()
    {
        bar = bar.menu_at(at + 2 + i, titled(section));
    }
    bar
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_two_commands_share_an_id_or_a_shortcut() {
        let all: Vec<_> = all().collect();
        for (i, a) in all.iter().enumerate() {
            for b in &all[i + 1..] {
                assert_ne!(a.id, b.id);
                if let (Some(x), Some(y)) = (&a.keys, &b.keys) {
                    assert_ne!(x, y, "{} and {}", a.id, b.id);
                }
            }
        }
    }

    #[test]
    fn the_menu_bar_has_the_commands_and_keeps_the_edit_menu_of_the_system() {
        let bar = menubar();
        assert!(bar.has_standard_edit_menu());
        assert!(bar.duplicate_ids().is_empty());
        let ids: Vec<_> = bar.ids().iter().map(|id| id.as_str().to_string()).collect();
        for c in all().filter(|c| !of_the_system(c)) {
            assert!(ids.iter().any(|id| id == c.id), "{}", c.id);
        }
    }
}
