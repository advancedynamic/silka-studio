//! What is easy to forget: commands that cannot run, undo on another page, a
//! folder that is gone, small windows, large pages, and no mouse at all.

mod common;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{fresh, places, Drive};
use silka::core::access::AccessRole;
use silka::core::input::{Modifiers, NamedKey};
use silka_studio::build_dialog::Stage;
use silka_studio::commands::{self, Scope};
use silka_studio::preview::Program;
use silka_studio::{app, BottomTab, Dialog, LeftTab, RightTab};
use studio_model::{Edit, Node, Value};
use studio_package::{Built, Phase, Progress};

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

fn enabled(d: &Drive) -> BTreeSet<&'static str> {
    commands::all()
        .filter(|c| c.is_enabled(&d.studio))
        .map(|c| c.id)
        .collect()
}

#[test]
fn a_command_that_cannot_run_is_off_and_does_nothing() {
    let mut d = Drive::start();
    let without = enabled(&d);
    assert!(without.contains("file.new") && without.contains("file.open"));
    for id in [
        "file.save",
        "edit.undo",
        "run.preview",
        "run.build",
        "view.data",
        "page.add",
    ] {
        assert!(!without.contains(id), "{id} without a project");
        assert!(!d.studio.run(id), "{id} without a project");
    }

    d.create("blank");
    d.studio.select(Vec::new());
    d.settle();
    let empty = enabled(&d);
    for id in [
        "edit.undo",
        "edit.redo",
        "edit.delete",
        "edit.duplicate",
        "edit.select_all",
        "arrange.up",
        "arrange.down",
        "arrange.row",
        "file.save",
        "run.stop",
        "view.fit",
    ] {
        assert!(!empty.contains(id), "{id} on an empty page");
        assert!(!d.studio.run(id), "{id} on an empty page");
    }

    d.studio.insert_kind("button");
    d.studio.insert_kind("text");
    d.settle();
    let first = d.root().children[0].id.clone();
    d.studio.select(vec![first]);
    let on = enabled(&d);
    assert!(!on.contains("arrange.up") && on.contains("arrange.down"));
    assert!(on.contains("edit.undo") && on.contains("edit.select_all"));

    d.studio.set_zoom(9.0);
    assert!(!enabled(&d).contains("view.zoom_in"));
    d.studio.set_zoom(0.0);
    assert!(!enabled(&d).contains("view.zoom_out"));
}

#[test]
fn nothing_changes_behind_a_dialog() {
    let mut d = Drive::with("blank");
    d.studio.insert_kind("button");
    d.studio.run("file.settings");
    d.settle();
    assert_eq!(d.studio.dialog.peek(), Some(Dialog::Project));
    let before = d.root();
    for command in commands::all() {
        assert!(!d.studio.run(command.id), "{} behind a dialog", command.id);
    }
    assert_eq!(d.root(), before);
}

#[test]
fn every_command_that_is_on_does_its_work() {
    let ids: Vec<_> = commands::all().map(|c| c.id).collect();
    let mut never = Vec::new();
    for id in ids {
        let mut d = Drive::with("form");
        d.studio
            .preview
            .launch_with(|_| Err("not in a test".into()));
        d.studio.add_page();
        d.settle();
        let home = d.studio.peek(|p| p.pages[0].id.clone()).unwrap();
        d.studio.open_page(&home);
        d.studio.renaming.set(None);
        // In the middle, so that it can go up and down, and something to redo.
        let card = d.root().children[0].clone();
        d.studio.select(vec![card.children[1].id.clone()]);
        d.studio.run("edit.copy");
        d.studio.run("edit.duplicate");
        d.studio.run("edit.duplicate");
        d.studio.run("edit.undo");
        d.studio
            .select(vec![d.root().children[0].children[1].id.clone()]);
        match id {
            "arrange.unwrap" => {
                d.studio.run("arrange.row");
            }
            "run.stop" => {
                d.studio.preview.running.set(true);
            }
            "view.fit" => d.studio.set_zoom(1.0),
            "page.start" => {
                let other = d.studio.peek(|p| p.pages[1].id.clone()).unwrap();
                d.studio.open_page(&other);
            }
            _ => {}
        }
        d.settle();
        let before = (
            d.studio.settings.peek(),
            d.studio.revision.peek(),
            d.focus_label(),
            d.ui.access_dump(),
        );
        if id == "file.reveal" {
            // It would open a window of the system.
            assert!(commands::find(id).unwrap().is_enabled(&d.studio));
            continue;
        }
        if !d.studio.run(id) {
            never.push(id);
            continue;
        }
        d.settle();
        let quiet = [
            "edit.copy",
            "file.quit",
            "run.preview",
            "file.open",
            "run.stop",
            "view.actual_size",
        ];
        if !quiet.contains(&id) {
            let after = (
                d.studio.settings.peek(),
                d.studio.revision.peek(),
                d.focus_label(),
                d.ui.access_dump(),
            );
            assert!(before != after, "{id} changes nothing that can be seen");
        }
    }
    assert!(never.is_empty(), "these could not be used: {never:?}");
}

#[test]
fn a_shortcut_of_one_key_is_only_for_the_page() {
    for command in commands::all() {
        let Some((modifiers, key)) = &command.keys else {
            continue;
        };
        if !modifiers.contains(Modifiers::COMMAND) && !key.is(NamedKey::Function(2)) {
            assert_eq!(command.scope, Scope::Page, "{} breaks typing", command.id);
        }
    }
}

// ---------------------------------------------------------------------------
// Selecting and undo
// ---------------------------------------------------------------------------

#[test]
fn several_components_are_moved_changed_and_removed_together() {
    let mut d = Drive::with("blank");
    for kind in ["button", "text", "divider", "card"] {
        let root = d.root().id;
        d.studio.select(vec![root]);
        d.studio.insert_kind(kind);
    }
    d.settle();
    let ids: Vec<_> = d.root().children.iter().map(|n| n.id.clone()).collect();
    let at = |d: &Drive, i: usize| d.on_canvas(&ids[i]).center();
    let (a, b) = (at(&d, 0), at(&d, 1));
    d.click_at(a);
    d.click_with(b, Modifiers::SHIFT);
    assert_eq!(d.studio.selection.peek(), ids[..2]);

    // Dragging one of them takes both along, in their order.
    let card = d.on_canvas(&ids[3]);
    let into = silka::paint::Point::new(card.center().x, card.center().y);
    d.drag(a, into);
    let inside: Vec<_> = d
        .node(&ids[3])
        .children
        .iter()
        .map(|n| n.id.clone())
        .collect();
    let both: Vec<_> = inside.iter().filter(|id| ids[..2].contains(id)).collect();
    assert_eq!(both, [&ids[0], &ids[1]]);
    assert_eq!(d.studio.selection.peek(), ids[..2], "they stay selected");

    d.studio.run("edit.delete");
    d.settle();
    assert_eq!(d.root().children.len(), 2);
    assert!(d.root().find(&ids[0]).is_none() && d.root().find(&ids[1]).is_none());
    d.cmd('z');
    let mut back = d.studio.selection.peek();
    back.sort();
    let mut both = ids[..2].to_vec();
    both.sort();
    assert_eq!(back, both, "what came back is selected");
}

#[test]
fn undo_shows_the_page_it_changes() {
    let mut d = Drive::with("blank");
    let home = d.studio.page.peek();
    d.studio.insert_kind("button");
    d.settle();
    let button = d.first("button").id;
    d.fill("Text", "Send");
    d.studio.add_page();
    d.studio.renaming.set(None);
    let second = d.studio.page.peek();
    d.studio.insert_kind("card");
    d.settle();
    d.studio.open_page(&home);
    d.settle();

    d.studio.undo();
    d.settle();
    assert_eq!(d.studio.page.peek(), second, "the card was on this page");
    assert!(d.kinds().is_empty());
    d.studio.undo();
    d.settle();
    assert_eq!(d.studio.page.peek(), home, "the page itself is gone again");
    d.studio.undo();
    d.settle();
    assert_ne!(d.node(&button).prop("label"), Value::text("Send"));
    assert_eq!(d.studio.selection.peek(), std::slice::from_ref(&button));
    for _ in 0..3 {
        d.studio.redo();
        d.settle();
    }
    assert_eq!(d.studio.page.peek(), second);
    assert_eq!(d.kinds(), ["card"]);
    assert_eq!(d.studio.selection.peek(), [d.first("card").id]);
}

// ---------------------------------------------------------------------------
// The folder is gone
// ---------------------------------------------------------------------------

#[test]
fn a_folder_that_disappears_is_said_and_the_work_is_kept() {
    let mut d = Drive::with("blank");
    let (folder, away) = (d.folder(), d.base.join("away"));
    d.studio.insert_kind("button");
    d.settle();
    std::fs::rename(&folder, &away).unwrap();
    d.studio.check_disk();
    d.settle();
    d.wait();
    assert_eq!(d.studio.dialog.peek(), Some(Dialog::Lost));
    d.click("Later");
    d.studio.check_disk();
    d.settle();
    assert_eq!(d.studio.dialog.peek(), None, "it is said once");
    assert_eq!(d.kinds(), ["button"]);

    d.cmd('s');
    assert_eq!(d.studio.dialog.peek(), Some(Dialog::Lost), "saving asks");
    assert!(
        !folder.exists(),
        "nothing was made behind the back of the user"
    );
    d.click("Save it there again");
    assert!(!d.studio.is_dirty());
    assert_eq!(studio_model::load(&folder).unwrap().pages[0].root, d.root());
}

#[test]
fn a_lost_folder_that_comes_back_is_simply_used() {
    let mut d = Drive::with("blank");
    let (folder, away) = (d.folder(), d.base.join("away"));
    std::fs::rename(&folder, &away).unwrap();
    d.studio.check_disk();
    d.settle();
    d.click("Later");
    std::fs::rename(&away, &folder).unwrap();
    d.studio.insert_kind("button");
    d.settle();
    d.cmd('s');
    assert_eq!(d.studio.dialog.peek(), None);
    assert!(!d.studio.is_dirty());
}

#[test]
fn a_damaged_recovery_file_does_not_stop_the_studio() {
    let base = fresh();
    std::fs::create_dir_all(base.join("data/recovery")).unwrap();
    std::fs::write(base.join("data/recovery/0000.json"), "{\"name\": ").unwrap();
    let mut d = Drive::start_with(app(places(&base)), base, 1200.0, 800.0);
    d.studio.offer_recovery();
    d.settle();
    assert_eq!(d.studio.dialog.peek(), None);
}

// ---------------------------------------------------------------------------
// Sizes
// ---------------------------------------------------------------------------

#[test]
fn a_small_window_keeps_its_controls_apart_and_inside() {
    for (width, height) in [
        (900.0, 560.0),
        (700.0, 420.0),
        (420.0, 300.0),
        (120.0, 90.0),
    ] {
        let mut d = Drive::start_in(fresh(), width, height);
        d.create("form");
        d.studio.run("view.data");
        d.settle();
        for tab in [RightTab::Properties, RightTab::Layout, RightTab::Actions] {
            d.studio.right_tab.set(tab);
            d.settle();
        }
        if width < 900.0 {
            // Smaller than the window can be made; it only must not break.
            continue;
        }
        let bar = d.tag("toolbar");
        let tree = d.ui.access_tree();
        let mut buttons: Vec<_> = tree
            .entries()
            .iter()
            .filter(|e| e.node.role == AccessRole::Button && bar.contains(e.bounds.center()))
            .collect();
        assert!(buttons.len() >= 8, "the toolbar is there");
        buttons.sort_by(|a, b| a.bounds.min_x().total_cmp(&b.bounds.min_x()));
        for pair in buttons.windows(2) {
            assert!(
                pair[0].bounds.max_x() <= pair[1].bounds.min_x() + 0.5,
                "{:?} is on {:?}",
                pair[0].node.label,
                pair[1].node.label
            );
        }
        assert!(buttons.last().unwrap().bounds.max_x() <= width);
        assert!(d.tag("desk").size.width >= 200.0, "room for the page");
    }
}

/// Generous in a debug build, which is many times slower than what people get.
fn budget(milliseconds: u64) -> Duration {
    let slow = if cfg!(debug_assertions) { 10 } else { 1 };
    let scale = std::env::var("SILKA_BENCH_SCALE")
        .ok()
        .and_then(|s| s.parse::<f64>().ok())
        .unwrap_or(1.0);
    Duration::from_millis(milliseconds * slow).mul_f64(scale)
}

#[test]
fn a_page_with_300_components_stays_quick() {
    let mut d = Drive::with("blank");
    let mut card = Node::new("card");
    for i in 0..300 {
        let mut node = Node::new(if i % 3 == 0 { "button" } else { "text_field" });
        node.props
            .insert("label".into(), Value::text(format!("c{i}")));
        card.children.push(node);
    }
    let (page, parent) = (d.studio.page.peek(), d.root().id);
    d.studio.edit(Edit::InsertNode {
        page,
        parent,
        index: 0,
        node: card,
    });
    d.settle();
    let id = d.root().children[0].children[150].id.clone();
    let median = |mut times: Vec<Duration>| {
        times.sort();
        times[times.len() / 2]
    };
    for tab in [LeftTab::Components, LeftTab::Layers] {
        d.studio.open_left(tab);
        d.studio.select(vec![id.clone()]);
        d.settle();
        let at = d.control("Text");
        d.click_at(at);
        let typed = (0..7).map(|_| {
            let start = Instant::now();
            d.ui.type_text("x");
            d.ui.frame();
            start.elapsed()
        });
        let typed = median(typed.collect());
        let selected = (0..7).map(|i| {
            let id = d.root().children[0].children[140 + i].id.clone();
            let start = Instant::now();
            d.studio.select(vec![id]);
            d.ui.frame();
            start.elapsed()
        });
        let selected = median(selected.collect());
        eprintln!("300 components, {tab:?}: a letter {typed:?}, a selection {selected:?}");
        assert!(typed < budget(33), "a letter takes {typed:?}");
        assert!(selected < budget(33), "a selection takes {selected:?}");
        d.settle();
    }
    d.studio
        .set_prop("label", Some(Value::from_typed("=price *")), false)
        .unwrap();
    d.wait();
    assert_eq!(d.studio.found.peek().len(), 1, "the window catches up");
}

// ---------------------------------------------------------------------------
// Without a mouse, and without a screen
// ---------------------------------------------------------------------------

#[test]
fn a_form_is_made_with_the_keyboard_alone() {
    let mut d = Drive::start();
    // The start screen: Tab to the empty project.
    for _ in 0..40 {
        if d.focus_label().as_deref() == Some("Blank") {
            break;
        }
        d.key(NamedKey::Tab);
    }
    assert_eq!(d.focus_label().as_deref(), Some("Blank"));
    d.key(NamedKey::Enter);
    d.cmd('a');
    d.type_text("Keys");
    d.key(NamedKey::Enter);
    assert!(d.has_focus("canvas"), "a new page has the keyboard");

    d.cmd('1');
    d.type_text("card");
    d.key(NamedKey::Enter);
    assert_eq!(d.kinds(), ["card"]);
    d.cmd('1');
    d.cmd('a');
    d.type_text("button");
    d.key(NamedKey::Enter);
    let button = d.first("button").id;
    assert_eq!(d.studio.selection.peek(), std::slice::from_ref(&button));

    d.cmd('4');
    assert!(d.ui_typing(), "the first property has the keyboard");
    d.cmd('a');
    d.type_text("Go");
    assert_eq!(d.node(&button).prop("label"), Value::text("Go"));
    d.key(NamedKey::Escape);
    assert!(d.has_focus("canvas"), "Escape goes back to the page");

    d.cmd('5');
    assert_eq!(
        d.focus_label().as_deref(),
        Some("Add an action: When clicked")
    );
    d.key(NamedKey::Enter);
    d.key(NamedKey::ArrowDown);
    d.key(NamedKey::ArrowDown);
    d.key(NamedKey::Enter);
    assert_eq!(d.node(&button).events["click"].len(), 1);
}

#[test]
fn a_screen_reader_can_name_everything_that_can_be_used() {
    for template in ["blank", "form", "dashboard"] {
        let mut d = Drive::with(template);
        for tab in [LeftTab::Components, LeftTab::Layers, LeftTab::Pages] {
            for bottom in [BottomTab::Problems, BottomTab::Data, BottomTab::History] {
                d.studio.open_left(tab);
                d.studio.change_settings(|s| s.bottom = true);
                d.studio.bottom_tab.set(bottom);
                d.settle();
                let tree = d.ui.access_tree();
                for entry in tree.entries() {
                    let used = matches!(
                        entry.node.role,
                        AccessRole::Button
                            | AccessRole::TextInput
                            | AccessRole::MultilineTextInput
                            | AccessRole::Switch
                            | AccessRole::CheckBox
                    );
                    let named = entry.node.label.as_deref().is_some_and(|l| !l.is_empty());
                    assert!(
                        !used || named,
                        "{template}, {tab:?}, {bottom:?}: no name for {:?} at {:?}",
                        entry.node,
                        entry.bounds
                    );
                }
            }
        }
    }
}

#[test]
fn a_screen_reader_hears_where_the_arrows_go_in_the_layers() {
    let mut d = Drive::with("form");
    d.studio.select(Vec::new());
    d.studio.run("view.layers");
    d.settle();
    d.key(NamedKey::ArrowDown);
    d.key(NamedKey::ArrowDown);
    let card = d.root().children[0].name.clone();
    let heard = d.focus_label().unwrap();
    assert!(heard.starts_with(&format!("Layers: {card}")), "{heard}");
}

#[test]
fn problems_are_found_when_a_project_is_opened_or_changed_from_outside() {
    let mut d = Drive::with("blank");
    d.studio.insert_kind("button");
    d.studio
        .set_prop("label", Some(Value::from_typed("=price *")), false)
        .unwrap();
    d.studio.save();
    d.wait();
    assert_eq!(d.studio.found.peek().len(), 1);
    let (base, folder) = (d.base.clone(), d.folder());
    drop(d);

    let mut d = Drive::start_in(base, 1200.0, 800.0);
    d.studio.open(&folder);
    d.settle();
    d.wait();
    assert_eq!(d.studio.found.peek().len(), 1);
    assert!(d.ui.has_label("1 problem"));

    let mut other = studio_model::load(&folder).unwrap();
    other.pages[0].root.children.clear();
    std::thread::sleep(Duration::from_millis(20));
    studio_model::save(&other, &folder).unwrap();
    d.studio.check_disk();
    d.settle();
    d.wait();
    assert!(d.studio.found.peek().is_empty());

    // Closed while the check still runs: nothing of it comes back.
    d.studio.insert_kind("button");
    d.studio
        .set_prop("label", Some(Value::from_typed("=price *")), false)
        .unwrap();
    d.studio.save();
    d.studio.run("file.close");
    d.wait();
    assert!(d.studio.folder.peek().is_none());
    assert!(d.studio.found.peek().is_empty());
}

// ---------------------------------------------------------------------------
// The panels with a module of their own
// ---------------------------------------------------------------------------

struct Fake {
    over: Arc<AtomicBool>,
    stopped: Arc<AtomicUsize>,
}

impl Program for Fake {
    fn ended(&mut self) -> Option<bool> {
        self.over.load(Ordering::SeqCst).then_some(true)
    }

    fn stop(&mut self) {
        self.stopped.fetch_add(1, Ordering::SeqCst);
    }
}

#[test]
fn a_preview_gets_the_work_that_is_not_saved() {
    let mut d = Drive::with("blank");
    let (over, stopped) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicUsize::new(0)),
    );
    let seen: Arc<std::sync::Mutex<Vec<PathBuf>>> = Arc::default();
    let (o, s, log) = (over.clone(), stopped.clone(), seen.clone());
    d.studio.preview.launch_with(move |folder: &Path| {
        log.lock().unwrap().push(folder.to_path_buf());
        Ok(Box::new(Fake {
            over: o.clone(),
            stopped: s.clone(),
        }))
    });
    std::fs::create_dir_all(d.folder().join("assets")).unwrap();
    std::fs::write(d.folder().join("assets/logo.png"), b"picture").unwrap();
    d.studio.insert_kind("button");
    d.settle();
    assert!(d.studio.run("run.preview"));
    d.settle();
    let folder = seen.lock().unwrap()[0].clone();
    assert_ne!(folder, d.folder());
    let copy = studio_model::load(&folder).unwrap();
    assert_eq!(copy.pages[0].root, d.root(), "with the button");
    assert!(folder.join("assets/logo.png").is_file());
    assert!(d.studio.is_dirty(), "a preview does not save");
    assert!(d.ui.has_label("Stop"));

    assert!(d.studio.run("run.preview"), "again, with what changed");
    assert_eq!(stopped.load(Ordering::SeqCst), 1, "the first one is closed");
    over.store(true, Ordering::SeqCst);
    d.wait();
    assert!(!d.studio.preview.running.peek(), "it was closed by itself");

    d.studio
        .preview
        .launch_with(|_| Err("There is no player.".into()));
    d.studio.run("run.preview");
    let said = d.studio.toasts.items();
    assert_eq!(said.last().unwrap().title(), "There is no player.");
    d.settle();
    assert!(!d.studio.preview.running.peek());
}

#[test]
fn a_build_saves_shows_its_progress_and_its_result() {
    let mut d = Drive::with("blank");
    d.studio.build.build_with(|order, progress| {
        assert!(
            studio_model::load(&order.folder).unwrap().pages[0]
                .root
                .children
                .len()
                == 1
        );
        progress(Progress {
            phase: Phase::Note,
            fraction: 0.5,
            message: "note".into(),
        });
        Ok(Built {
            files: vec![order.form.place.join("Test.zip")],
            notes: vec!["It is not signed.".into()],
        })
    });
    d.studio.insert_kind("button");
    d.studio.run("run.build");
    d.settle();
    assert_eq!(d.studio.dialog.peek(), Some(Dialog::Build));
    let mut form = d.studio.build.form.peek().unwrap();
    form.place = d.base.join("out");
    d.studio.build.form.set(Some(form));
    d.settle();
    let at = d.control("Build");
    d.click_at(at);
    d.wait();
    assert!(!d.studio.is_dirty(), "what is built is what is saved");
    assert!(matches!(d.studio.build.stage.peek(), Stage::Done(_)));
    assert!(d.ui.has_label("Test.zip") && d.ui.has_label("It is not signed."));
}

#[test]
fn a_project_with_a_mistake_is_not_built() {
    let mut d = Drive::with("blank");
    d.studio.build.build_with(|_, _| panic!("not built"));
    d.studio.insert_kind("button");
    d.studio
        .set_prop("label", Some(Value::from_typed("=price *")), false)
        .unwrap();
    d.studio.run("run.build");
    d.studio.start_build();
    d.wait();
    assert!(matches!(d.studio.build.stage.peek(), Stage::Failed(_)));
}

#[test]
fn data_is_added_renamed_and_removed() {
    let mut d = Drive::with("blank");
    d.studio.run("view.data");
    d.settle();
    let at = d.control("Add data");
    d.click_at(at);
    d.choose("Variable: Number");
    let at = d.control("Add data");
    d.click_at(at);
    d.choose("Rows in the project");
    d.fill("Name of variable", "total");
    d.fill("Start value of total", "12");
    let (variables, sources) = d
        .studio
        .peek(|p| (p.variables.clone(), p.sources.clone()))
        .unwrap();
    assert_eq!(variables[0].name, "total");
    assert_eq!(variables[0].initial, Value::Number(12.0));
    assert_eq!(sources.len(), 1);
    d.click(&format!("Remove {}", sources[0].name));
    assert_eq!(d.studio.peek(|p| p.sources.len()), Some(0));
    d.studio.undo();
    assert_eq!(d.studio.peek(|p| p.sources.len()), Some(1));
}
