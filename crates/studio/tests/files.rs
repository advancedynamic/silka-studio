//! Saving, opening, and what happens when something goes wrong in between.

mod common;

use common::{fresh, Drive};
use silka::core::input::NamedKey;
use silka_studio::files::Next;
use silka_studio::Dialog;

#[test]
fn a_project_is_saved_and_opened_again_from_the_recent_list() {
    let mut d = Drive::with("blank");
    d.studio.insert_kind("button");
    d.settle();
    assert!(d.studio.is_dirty());
    d.cmd('s');
    assert!(!d.studio.is_dirty());
    let saved = d.root();
    let base = d.base.clone();
    drop(d);
    let mut d = Drive::start_in(base, 1200.0, 800.0);
    d.click("Test");
    assert!(d.studio.is_open());
    assert_eq!(d.root(), saved);
}

#[test]
fn closing_with_unsaved_work_asks_first() {
    let mut d = Drive::with("blank");
    d.studio.insert_kind("button");
    d.settle();
    d.studio.leave(Next::Start);
    d.settle();
    assert!(d.studio.is_open(), "nothing is lost without a question");
    d.key(NamedKey::Escape);
    assert!(d.studio.is_open());
    assert!(d.studio.dialog.peek().is_none());
    d.studio.leave(Next::Start);
    d.settle();
    d.click("Save");
    assert!(!d.studio.is_open());
    d.studio.open(&d.folder());
    d.settle();
    assert_eq!(d.kinds(), ["button"]);
}

#[test]
fn quitting_without_saving_leaves_the_files_as_they_were() {
    let mut d = Drive::with("blank");
    let quit = std::rc::Rc::new(std::cell::Cell::new(false));
    let said = quit.clone();
    d.studio.on_exit(move || said.set(true));
    d.studio.insert_kind("button");
    d.settle();
    d.studio.leave(Next::Quit);
    d.settle();
    assert!(!quit.get());
    d.click("Don’t save");
    assert!(quit.get());
    let base = d.base.clone();
    let folder = d.folder();
    drop(d);
    let mut d = Drive::start_in(base, 1200.0, 800.0);
    assert!(
        d.studio.recoveries().is_empty(),
        "what was dropped is not offered again"
    );
    d.studio.open(&folder);
    d.settle();
    assert!(d.kinds().is_empty());
}

#[test]
fn work_that_was_not_saved_comes_back_after_a_crash() {
    let mut d = Drive::with("blank");
    d.studio.insert_kind("button");
    d.settle();
    d.wait();
    assert!(d.studio.is_dirty());
    assert_eq!(
        d.studio.recoveries().len(),
        1,
        "the work is kept beside the project"
    );
    let base = d.base.clone();
    // The process ends here without closing the project.
    drop(d);
    let mut d = Drive::start_in(base, 1200.0, 800.0);
    d.studio.offer_recovery();
    d.settle();
    assert!(matches!(d.studio.dialog.peek(), Some(Dialog::Restore(_))));
    d.click("Restore");
    assert_eq!(d.kinds(), ["button"]);
    assert!(d.studio.is_dirty(), "it still has to be saved");
    d.cmd('s');
    assert!(d.studio.recoveries().is_empty());
}

#[test]
fn files_changed_by_another_program_are_read_again() {
    let mut d = Drive::with("blank");
    let folder = d.folder();
    let mut other = studio_model::load(&folder).unwrap();
    other.name = "Changed outside".into();
    std::thread::sleep(std::time::Duration::from_millis(20));
    studio_model::save(&other, &folder).unwrap();
    d.studio.check_disk();
    d.settle();
    d.wait();
    assert_eq!(
        d.studio.peek(|p| p.name.clone()).unwrap(),
        "Changed outside"
    );
}

#[test]
fn unsaved_work_is_not_lost_when_another_program_changed_the_files() {
    let mut d = Drive::with("blank");
    let folder = d.folder();
    let mut other = studio_model::load(&folder).unwrap();
    other.name = "Changed outside".into();
    d.studio.insert_kind("button");
    d.settle();
    std::thread::sleep(std::time::Duration::from_millis(20));
    studio_model::save(&other, &folder).unwrap();
    assert!(
        !d.studio.save(),
        "saving does not write over it without asking"
    );
    d.settle();
    assert_eq!(d.studio.dialog.peek(), Some(Dialog::Changed));
    assert_eq!(studio_model::load(&folder).unwrap().name, "Changed outside");
    d.click("Keep mine");
    assert_eq!(d.kinds(), ["button"]);
    assert_eq!(studio_model::load(&folder).unwrap().name, "Test");
}

#[test]
fn a_copy_is_saved_under_another_name() {
    let mut d = Drive::with("blank");
    d.studio.insert_kind("button");
    d.studio.ask_save_as();
    d.settle();
    d.fill("Project name", "Second");
    d.key(NamedKey::Enter);
    assert!(d.base.join("projects/Second").is_dir());
    assert_eq!(d.studio.folder.peek(), Some(d.base.join("projects/Second")));
    let first = studio_model::load(&d.folder()).unwrap();
    assert!(
        first.pages[0].root.children.is_empty(),
        "the first stays as saved"
    );
}

#[test]
fn a_folder_without_a_project_is_refused_with_a_reason() {
    let base = fresh();
    let empty = base.join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    let mut d = Drive::start_in(base, 1200.0, 800.0);
    d.studio.open(&empty);
    d.settle();
    assert!(!d.studio.is_open());
    assert!(d.studio.dialog.peek().is_some() || !d.studio.toasts.items().is_empty());
}

#[test]
fn saving_is_not_taken_for_a_change_from_outside() {
    let mut d = Drive::with("blank");
    for _ in 0..2 {
        d.studio.insert_kind("button");
        d.settle();
        d.wait();
        d.studio.check_disk();
        d.wait();
        assert!(
            d.studio.is_dirty(),
            "the copy for a crash changes nothing here"
        );
        d.cmd('s');
        d.studio.check_disk();
        d.wait();
        assert_eq!(d.studio.dialog.peek(), None);
        assert!(!d.studio.is_dirty());
        assert!(d.studio.undo_label().is_some(), "nothing was read again");
    }
}

#[test]
fn a_folder_chosen_in_the_dialog_of_the_system_is_used() {
    let mut d = Drive::with("blank");
    let folder = d.folder();
    let base = d.base.clone();
    drop(d);
    d = Drive::start_in(base.clone(), 1200.0, 800.0);
    d.click("Blank");
    d.click("Choose…");
    let other = base.join("elsewhere");
    std::fs::create_dir_all(&other).unwrap();
    assert!(d.studio.answer(&other));
    d.settle();
    match d.studio.dialog.peek() {
        Some(Dialog::New { place, .. }) => assert_eq!(place, other.display().to_string()),
        other => panic!("{other:?}"),
    }
    d.click("Cancel");
    d.click("Open a project…");
    assert!(d.studio.answer(&folder));
    d.settle();
    assert_eq!(d.studio.folder.peek(), Some(folder));
}
