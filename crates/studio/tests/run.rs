//! Running, building and history, with real Git repositories in temporary
//! folders, a program that behaves like the player, and builds that only
//! pretend. Nothing here uses the network, the keychain or any other service.

mod common;

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::{fresh, places, Camera, Drive};
use silka_studio::build_dialog::{Exported, Part, Stage};
use silka_studio::git::library::{uses, Content};
use silka_studio::git::merge::Keep;
use silka_studio::git::run::Tool;
use silka_studio::git::{History, Overview, Shown};
use silka_studio::settings::Person;
use silka_studio::{app, BottomTab, Dialog};
use studio_model::Value;
use studio_package::{BuildError, Built, Phase, Progress, Target};

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// What was asked of something that only pretends.
type Seen<T> = Arc<Mutex<Vec<T>>>;

/// Variables that keep Git away from the settings of whoever runs the tests.
fn clean(base: &Path) -> Vec<(String, OsString)> {
    let config = base.join("gitconfig");
    if !config.exists() {
        std::fs::write(&config, "[protocol \"file\"]\n\tallow = always\n").unwrap();
    }
    vec![
        ("GIT_CONFIG_GLOBAL".into(), config.into()),
        ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
    ]
}

/// Git as another program would use it.
fn git(base: &Path, folder: &Path, arguments: &[&str]) -> String {
    let done = Command::new("git")
        .args([
            "-c",
            "user.name=Other",
            "-c",
            "user.email=other@example.com",
        ])
        .args(arguments)
        .current_dir(folder)
        .envs(clean(base))
        .output()
        .unwrap();
    assert!(
        done.status.success(),
        "git {arguments:?}: {}",
        String::from_utf8_lossy(&done.stderr)
    );
    String::from_utf8_lossy(&done.stdout).trim_end().to_string()
}

/// A Studio of somebody with a name.
fn studio_of(base: PathBuf, who: &str) -> Drive {
    let d = Drive::start_with(app(places(&base)), base, 1440.0, 900.0);
    *d.studio.history.tool.borrow_mut() = Tool {
        env: clean(&d.base),
        ..Tool::default()
    };
    d.studio.change_settings(|s| {
        s.person = Person {
            name: who.into(),
            email: String::new(),
        };
    });
    d
}

fn with_project(who: &str, template: &str) -> Drive {
    let mut d = studio_of(fresh(), who);
    d.create(template);
    open_history(&mut d);
    d
}

fn open_history(d: &mut Drive) {
    d.studio.ask_version();
    d.settle();
    d.wait();
}

fn overview(d: &Drive) -> Overview {
    match &*d.studio.history.history.peek() {
        History::Kept(overview) => overview.clone(),
        other => panic!("no history: {other:?}"),
    }
}

fn save_version(d: &mut Drive, note: &str) {
    d.studio.history.note.set(note.into());
    d.studio.save_version();
    d.wait();
    assert_eq!(d.studio.history.error.peek(), None);
}

fn label_button(d: &mut Drive, words: &str) {
    let id = d.first("button").id;
    d.studio.select(vec![id]);
    d.studio
        .set_prop("label", Some(Value::text(words)), false)
        .unwrap();
    d.settle();
}

fn button_label(d: &Drive) -> Value {
    d.first("button").prop("label")
}

/// Frames until something in another program happened.
fn until(d: &mut Drive, what: &str, done: impl Fn(&Drive) -> bool) {
    let start = Instant::now();
    while !done(d) {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "never: {what}\n{}",
            d.ui.access_dump()
        );
        std::thread::sleep(Duration::from_millis(10));
        d.settle();
    }
}

#[cfg(unix)]
fn log_of(d: &Drive) -> Vec<String> {
    let entries = d.studio.preview.entries.peek();
    entries
        .list
        .iter()
        .map(|e| format!("{} | {}", e.text, e.detail))
        .collect()
}

// ---------------------------------------------------------------------------
// The preview
// ---------------------------------------------------------------------------

/// A program that speaks like the player. It writes its options and what it
/// hears into the folder `heard`.
#[cfg(unix)]
fn player(base: &Path, reload: bool, extra: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let file = base.join("player.sh");
    let heard = base.join("heard");
    let script = format!(
        r#"#!/bin/sh
echo "start $2" >> "{heard}"
[ "$SILKA_PLAYER_LOG" = 1 ] || exit 9
echo 'silka-run {{"event":"hello","version":1,"reload":{reload}}}'
{extra}
while read -r line; do
  echo "$line" >> "{heard}"
  grep -c '"kind": "button"' "$1"/pages/*.json >> "{heard}"
done
echo end >> "{heard}"
"#,
        heard = heard.display(),
    );
    std::fs::write(&file, script).unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
    file
}

#[cfg(unix)]
fn heard(d: &Drive) -> String {
    std::fs::read_to_string(d.base.join("heard")).unwrap_or_default()
}

#[cfg(unix)]
const EVENTS: &str = r#"
echo 'silka-run {"event":"page","id":"PAGE"}'
echo 'silka-run {"event":"action","page":"PAGE","node":"","text":"Send was clicked"}'
echo 'silka-run {"event":"request","source":"people","method":"GET","address":"https://ann:pw1@api.example.com/people?key=abc123","status":200,"ms":42}'
echo 'silka-run {"event":"request","source":"people","method":"GET","address":"https://api.example.com/x","error":"No answer, token=abc123"}'
echo 'silka-run {"event":"message","text":"Saved","tone":"success"}'
echo 'silka-run {"event":"from tomorrow"}'
echo 'silka-run {broken'
echo 'an ordinary line'
"#;

#[cfg(unix)]
#[test]
fn a_running_preview_tells_what_it_does_and_follows_the_changes() {
    let mut d = Drive::with("blank");
    let page = d.studio.page.peek();
    let program = player(&d.base, true, &EVENTS.replace("PAGE", &page));
    d.studio.preview.use_player(program);
    d.studio.preview.follow_after.set(Duration::from_millis(20));
    d.studio.run("run.log");
    d.studio.run("run.preview");
    until(&mut d, "the message", |d| {
        log_of(d).iter().any(|l| l.contains("Saved"))
    });
    let log = log_of(&d).join("\n");
    assert!(log.contains("Send was clicked"), "{log}");
    assert!(log.contains("https://api.example.com/people"), "{log}");
    assert!(log.contains("200") && log.contains("42"), "{log}");
    for secret in ["pw1", "abc123"] {
        assert!(!log.contains(secret), "{log}");
        assert!(!d.ui.access_dump().contains(secret));
    }
    assert!(
        !log.contains("ordinary") && !log.contains("broken"),
        "{log}"
    );
    assert!(d.ui.access_dump().contains("Send was clicked"));

    d.studio.insert_kind("button");
    d.settle();
    until(&mut d, "the reload", |d| heard(d).contains("reload"));
    until(&mut d, "the button in the copy", |d| {
        heard(d).lines().last() == Some("1")
    });
    assert_eq!(heard(&d).matches("start").count(), 1, "the same program");
    assert!(!d.studio.preview.behind.peek());
    assert!(d.studio.is_dirty(), "following does not save");

    let copy = d
        .base
        .join("data/preview")
        .join(std::process::id().to_string());
    assert!(copy.join("project.json").is_file());
    d.studio.run("run.stop");
    d.settle();
    assert!(!d.studio.preview.running.peek());
}

#[cfg(unix)]
#[test]
fn a_player_that_cannot_reload_starts_again_on_the_same_page() {
    let mut d = Drive::with("admin");
    let page = d.studio.peek(|p| p.pages[1].id.clone()).unwrap();
    let extra = format!(r#"echo 'silka-run {{"event":"page","id":"{page}"}}'"#);
    let program = player(&d.base, false, &extra);
    d.studio.preview.use_player(program);
    d.studio.preview.follow_after.set(Duration::from_millis(20));
    d.studio.run("run.preview");
    until(&mut d, "the page", |d| {
        !log_of(d).is_empty() && log_of(d).len() > 1
    });
    d.studio.insert_kind("button");
    d.settle();
    until(&mut d, "another start", |d| {
        heard(d).contains(&format!("start --page={page}"))
    });
    assert!(heard(&d).starts_with("start \n"), "{}", heard(&d));

    // Without following it says that something is missing, and waits.
    d.studio.change_settings(|s| s.follow = false);
    d.studio.run("run.log");
    d.studio.insert_kind("button");
    d.settle();
    d.wait();
    assert!(d.studio.preview.behind.peek());
    assert!(d.ui.has_label("Show the changes"));
    let before = heard(&d).matches("start").count();
    d.click("Show the changes");
    until(&mut d, "a start by hand", |d| {
        heard(d).matches("start").count() == before + 1
    });
    d.studio.stop_preview();
}

/// The real player. It runs without a window here, and says and hears the same.
#[cfg(unix)]
#[test]
fn the_real_player_follows_the_studio() {
    use std::os::unix::fs::PermissionsExt;
    let real = common::built_player();
    let mut d = Drive::with("blank");
    let wrapper = d.base.join("player.sh");
    let script = format!("#!/bin/sh\nexec '{}' \"$@\" --headless\n", real.display());
    std::fs::write(&wrapper, script).unwrap();
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
    d.studio.preview.use_player(wrapper);
    d.studio.preview.follow_after.set(Duration::from_millis(20));
    d.studio.run("run.log");
    d.studio.run("run.preview");
    until(&mut d, "the first page", |d| !log_of(d).is_empty());

    // The page is renamed and gets another one, which the player goes to when
    // the first is taken away.
    d.studio.add_page();
    d.settle();
    let first = d.studio.peek(|p| p.pages[0].id.clone()).unwrap();
    let second = d.studio.peek(|p| p.pages[1].id.clone()).unwrap();
    d.studio.make_start_page(&second);
    d.studio.delete_page(&first);
    d.settle();
    let name = d.studio.peek(|p| p.pages[0].name.clone()).unwrap();
    until(&mut d, "the other page", |d| {
        log_of(d).iter().any(|line| line.contains(&name))
    });
    assert!(!d.studio.preview.behind.peek());
    d.studio.stop_preview();
}

#[cfg(unix)]
#[test]
fn a_preview_that_fails_says_why() {
    let mut d = Drive::with("blank");
    let program = player(
        &d.base,
        true,
        "echo 'No graphics adapter, password: hunter2' >&2; exit 3",
    );
    d.studio.preview.use_player(program);
    d.studio.run("run.preview");
    until(&mut d, "the end", |d| !d.studio.preview.running.peek());
    let log = log_of(&d).join("\n");
    assert!(log.contains("No graphics adapter"), "{log}");
    assert!(!log.contains("hunter2"), "{log}");
    assert!(log.contains("The preview stopped"), "{log}");
}

// ---------------------------------------------------------------------------
// Building
// ---------------------------------------------------------------------------

fn progress(fraction: f32, message: &str) -> Progress {
    Progress {
        phase: Phase::Building,
        fraction,
        message: message.into(),
    }
}

/// Folds the other parts away, so that this one is in sight.
fn only(d: &mut Drive, section: &str) {
    let all = [
        "Systems",
        "About the application",
        "Signing",
        "Where the files go",
        "Application",
        "Window",
        "Look",
        "Navigation",
        "Roles",
    ];
    d.studio.folded.update(|folded| {
        folded.extend(all.map(String::from));
        folded.remove(section);
    });
    d.settle();
}

fn open_build(d: &mut Drive, targets: &[Target]) {
    d.studio.run("run.build");
    let mut form = d.studio.build.form.peek().unwrap();
    for target in Target::ALL {
        form.set_target(target, targets.contains(&target));
    }
    form.place = d.base.join("out");
    d.studio.build.form.set(Some(form));
    d.settle();
}

#[test]
fn several_systems_are_built_and_the_choices_are_remembered() {
    let mut d = Drive::with("blank");
    let orders: Seen<(Target, Option<String>)> = Arc::default();
    let log = orders.clone();
    d.studio.build.build_with(move |order, tell| {
        log.lock()
            .unwrap()
            .push((order.target, order.options.publisher.clone()));
        tell(progress(0.5, "Half way"));
        if order.target == Target::WindowsX64 {
            return Err(BuildError::NotOnThisSystem(
                "The runtime is missing.".into(),
            ));
        }
        Ok(Built {
            files: vec![order.form.place.join("Test.tar.gz")],
            notes: vec!["Not signed.".into()],
        })
    });
    let shown: Arc<Mutex<Vec<PathBuf>>> = Arc::default();
    let own = shown.clone();
    d.studio.build.show_with(move |file| {
        own.lock().unwrap().push(file.into());
        Ok(())
    });
    open_build(&mut d, &[Target::WindowsX64, Target::LinuxX64]);
    only(&mut d, "About the application");
    d.fill("Publisher", "Ann's Shop");
    let at = d.control("Build");
    d.click_at(at);
    d.wait();
    let Stage::Done(parts) = d.studio.build.stage.peek() else {
        panic!("one system is ready");
    };
    assert!(matches!(&parts[0].1, Part::Failed(why, _) if why.contains("runtime")));
    assert!(matches!(&parts[1].1, Part::Ready(_)));
    let ann = Some("Ann's Shop".to_string());
    assert_eq!(
        *orders.lock().unwrap(),
        [(Target::WindowsX64, ann.clone()), (Target::LinuxX64, ann)]
    );
    assert!(d.ui.has_label("Test.tar.gz") && d.ui.has_label("Not signed."));
    let show = if cfg!(target_os = "macos") {
        "Show in Finder"
    } else if cfg!(windows) {
        "Show in Explorer"
    } else {
        "Show the folder"
    };
    d.click(show);
    assert_eq!(*shown.lock().unwrap(), [d.base.join("out/Test.tar.gz")]);

    d.studio.close_dialog();
    d.studio.run("run.build");
    let form = d.studio.build.form.peek().unwrap();
    let targets: Vec<_> = form.picks.iter().map(|(t, _)| *t).collect();
    assert_eq!(targets, [Target::WindowsX64, Target::LinuxX64]);
    assert_eq!(form.choices.publisher, "Ann's Shop");
    assert_eq!(form.place, d.base.join("out"));
    for entry in walk(&d.folder()) {
        let text = std::fs::read_to_string(&entry).unwrap_or_default();
        assert!(!text.contains("Ann's Shop"), "{entry:?} is shared");
    }
}

fn walk(folder: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(folder).unwrap().flatten() {
        if entry.path().is_dir() {
            out.extend(walk(&entry.path()));
        } else {
            out.push(entry.path());
        }
    }
    out
}

#[test]
fn a_build_can_be_stopped_between_and_in_the_middle_of_systems() {
    let mut d = Drive::with("blank");
    let begun = Arc::new(AtomicBool::new(false));
    let own = begun.clone();
    d.studio.build.build_with(move |order, _| {
        assert_eq!(order.target, Target::WindowsX64, "the second never starts");
        own.store(true, Ordering::SeqCst);
        while !order.options.cancel.is_cancelled() {
            std::thread::sleep(Duration::from_millis(5));
        }
        Err(BuildError::Cancelled)
    });
    open_build(&mut d, &[Target::WindowsX64, Target::LinuxX64]);
    d.studio.start_build();
    until(&mut d, "the start", |_| begun.load(Ordering::SeqCst));
    d.studio.stop_build();
    d.wait();
    assert!(matches!(d.studio.build.stage.peek(), Stage::Choosing));
}

// Only a Mac can build and sign for Macs.
#[cfg(target_os = "macos")]
#[test]
fn signing_is_asked_for_in_full_before_anything_is_built() {
    let mut d = Drive::with("blank");
    let orders: Seen<Option<(String, Option<String>)>> = Arc::default();
    let log = orders.clone();
    d.studio.build.build_with(move |order, _| {
        let mac = order.options.mac_signing.as_ref();
        log.lock()
            .unwrap()
            .push(mac.map(|m| (m.identity.clone(), m.notary_profile.clone())));
        Ok(Built {
            files: Vec::new(),
            notes: Vec::new(),
        })
    });
    d.studio.build.identities_from(Vec::new);
    open_build(&mut d, &[Target::MacArm64]);
    only(&mut d, "Signing");
    d.click("With my Developer ID");
    d.wait();
    d.studio.start_build();
    d.wait();
    let Stage::Failed(why) = d.studio.build.stage.peek() else {
        panic!("a certificate is missing");
    };
    assert!(why.contains("certificate"), "{why}");
    assert!(orders.lock().unwrap().is_empty());

    d.studio.build.identities.set(None);
    let name = "Developer ID Application: Ann (T1)";
    d.studio
        .build
        .identities_from(move || vec![name.to_string()]);
    d.click("Not signed");
    d.click("With my Developer ID");
    d.wait();
    d.fill("Apple check", "ann-profile");
    d.studio.start_build();
    d.wait();
    assert_eq!(
        *orders.lock().unwrap(),
        [Some((name.to_string(), Some("ann-profile".to_string())))]
    );
}

#[test]
fn the_details_of_the_application_are_checked_in_the_build_dialog() {
    let mut d = Drive::with("blank");
    open_build(&mut d, &[Target::LinuxX64]);
    only(&mut d, "About the application");
    d.fill("Version", "2");
    assert!(d.ui.access_dump().contains("three numbers"));
    assert_ne!(d.studio.peek(|p| p.version.clone()).unwrap(), "2");
    d.fill("Version", "2.1.0");
    assert_eq!(d.studio.peek(|p| p.version.clone()).unwrap(), "2.1.0");
    d.fill("Identifier", "com.ann.shop");
    assert_eq!(d.studio.peek(|p| p.id.clone()).unwrap(), "com.ann.shop");
}

#[test]
fn a_field_that_is_scrolled_away_does_not_get_the_keyboard() {
    let mut d = Drive::with("blank");
    let version = d.studio.peek(|p| p.version.clone());
    d.studio.build.build_with(|_, _| Err(BuildError::Cancelled));
    // With every system open the fields are far down the next time.
    let here = Target::ALL.into_iter().filter(|target| {
        let outputs = target.outputs();
        outputs.iter().any(|o| o.available_here(*target).is_ok())
    });
    open_build(&mut d, &here.collect::<Vec<_>>());
    d.studio.start_build();
    d.wait();
    d.studio.close_dialog();
    d.settle();
    d.studio.run("run.build");
    d.settle();
    assert!(!d.ui_typing());
    d.type_text("7");
    assert_eq!(d.studio.peek(|p| p.version.clone()), version);
}

/// A screen reader can press what is scrolled away.
#[test]
fn a_press_on_something_scrolled_away_does_not_close_the_dialog() {
    let mut d = Drive::with("blank");
    // Every system before it is open, which pushes it out of the dialog.
    open_build(&mut d, &Target::ALL[..5]);
    d.access_click("Linux on ARM");
    assert!(matches!(d.studio.dialog.peek(), Some(Dialog::Build)));
    let form = d.studio.build.form.peek().unwrap();
    assert!(form.outputs(Target::LinuxArm64).is_some());
}

#[test]
fn a_project_is_exported_as_source_code() {
    let mut d = Drive::with("form");
    d.studio.run("run.export");
    let out = d.base.join("in rust");
    d.studio.build.export.place.set(out.clone());
    d.settle();
    d.click("Export");
    d.wait();
    let Exported::Done(report) = d.studio.build.export.state.peek() else {
        panic!("{:?}", d.studio.build.export.state.peek());
    };
    assert!(out.join("Cargo.toml").is_file());
    assert!(!report.written.is_empty());
    for todo in &report.todos {
        assert!(d.ui.access_dump().contains(&todo.message), "{todo:?}");
    }

    // What a developer changed stays, until somebody says otherwise.
    let own = report
        .written
        .iter()
        .find(|p| p.extension().is_some_and(|e| e == "rs"))
        .unwrap();
    std::fs::write(out.join(own), "// mine\n").unwrap();
    d.click("Export again");
    d.wait();
    assert_eq!(std::fs::read_to_string(out.join(own)).unwrap(), "// mine\n");
    d.click("Write over these as well");
    d.wait();
    assert_ne!(std::fs::read_to_string(out.join(own)).unwrap(), "// mine\n");
}

// ---------------------------------------------------------------------------
// History
// ---------------------------------------------------------------------------

#[test]
fn versions_are_saved_explained_and_gone_back_to() {
    let mut d = studio_of(fresh(), "");
    d.create("form");
    d.studio.run("history.save");
    d.settle();
    d.wait();
    assert_eq!(d.studio.bottom_tab.peek(), BottomTab::History);
    assert!(d.has_focus("version note"));
    std::fs::write(d.folder().join("notes.txt"), "mine").unwrap();
    d.type_text("Start");
    d.click("Save a version");
    assert!(d.ui.access_dump().contains("Fill in your name"));
    d.fill("Your name", "Ann");
    d.click("Save a version");
    d.wait();
    let first = overview(&d).versions[0].clone();
    assert_eq!((first.what.as_str(), first.who.as_str()), ("Start", "Ann"));
    let kept = git(
        &d.base,
        &d.folder(),
        &["ls-tree", "-r", "--name-only", "HEAD"],
    );
    assert!(kept.contains("project.json") && !kept.contains("notes.txt"));
    assert_eq!(
        git(&d.base, &d.folder(), &["status", "--porcelain"]),
        "?? notes.txt",
        "other Git programs see nothing strange"
    );

    let old = button_label(&d);
    let before = d.root();
    label_button(&mut d, "Order now");
    save_version(&mut d, "A better button");
    assert!(!d.studio.is_dirty());
    let all = overview(&d);
    assert_eq!(all.versions.len(), 2);
    assert!(!all.changed);
    d.click("A better button");
    d.wait();
    let dump = d.ui.access_dump();
    assert!(dump.contains("“Order now”"), "said in words: {dump}");

    // Nothing new, so nothing is saved.
    d.studio.save_version();
    d.wait();
    assert_eq!(overview(&d).versions.len(), 2);

    d.studio.look_at_version(&first);
    d.wait();
    assert!(d.ui.has_label("Go back to this version"));
    assert_eq!(button_label(&d), Value::text("Order now"), "only looking");
    d.click("Go back to this version");
    d.wait();
    assert_eq!(button_label(&d), old);
    assert_eq!(d.root(), before);
    assert_eq!(d.studio.dialog.peek(), None);
    d.studio.undo();
    assert_eq!(button_label(&d), Value::text("Order now"));
    assert_eq!(overview(&d).versions.len(), 2, "no version is lost");
}

#[test]
fn going_back_never_replaces_a_picture() {
    let mut d = with_project("Ann", "blank");
    let picture = d.folder().join("assets/logo.png");
    std::fs::create_dir_all(picture.parent().unwrap()).unwrap();
    std::fs::write(&picture, b"old").unwrap();
    d.studio
        .change_project(None, |p| p.icon = Some("assets/logo.png".into()))
        .unwrap();
    save_version(&mut d, "Old picture");
    let first = overview(&d).versions[0].clone();
    std::fs::write(&picture, b"new").unwrap();
    d.studio.go_back_to(&first);
    d.wait();
    assert_eq!(d.studio.history.error.peek(), None);
    assert_eq!(std::fs::read(&picture).unwrap(), b"new");
    let icon = d.studio.peek(|p| p.icon.clone()).unwrap().unwrap();
    assert_ne!(icon, "assets/logo.png");
    assert_eq!(std::fs::read(d.folder().join(icon)).unwrap(), b"old");
}

/// An old version is run in a window of its own, with its own pictures.
#[cfg(unix)]
#[test]
fn an_earlier_version_is_tried_out() {
    let mut d = with_project("Ann", "blank");
    std::fs::create_dir_all(d.folder().join("assets/icons")).unwrap();
    let picture = d.folder().join("assets/icons/logo.png");
    std::fs::write(&picture, b"old").unwrap();
    save_version(&mut d, "Before the button");
    std::fs::write(&picture, b"new").unwrap();
    d.studio.insert_kind("button");
    let first = overview(&d).versions[0].clone();
    d.studio.preview.use_player(player(&d.base, true, ""));
    d.studio.look_at_version(&first);
    d.wait();
    d.click("Try it out");
    d.wait();
    until(&mut d, "the start", |d| heard(d).contains("start"));
    let copy = d
        .base
        .join("data/preview")
        .join(std::process::id().to_string());
    let shown = studio_model::load(&copy).unwrap();
    assert!(
        shown.pages[0].root.children.is_empty(),
        "without the button"
    );
    assert_eq!(
        std::fs::read(copy.join("assets/icons/logo.png")).unwrap(),
        b"old"
    );
    assert_eq!(
        d.studio.preview.earlier.peek().as_deref(),
        Some("Before the button")
    );
    assert_eq!(d.kinds(), ["button"], "the project is as it was");
    d.studio.stop_preview();
}

#[test]
fn a_project_in_a_larger_folder_is_only_looked_at() {
    let mut d = studio_of(fresh(), "Ann");
    let outer = d.base.join("projects");
    d.create("blank");
    git(&d.base, &outer, &["init", "-q"]);
    std::fs::write(outer.join("other.txt"), "other").unwrap();
    git(&d.base, &outer, &["add", "."]);
    git(&d.base, &outer, &["commit", "-qm", "All of it"]);
    let head = git(&d.base, &outer, &["rev-parse", "HEAD"]);
    open_history(&mut d);
    let all = overview(&d);
    assert_eq!(all.inside.as_deref(), Some(outer.as_path()));
    assert_eq!(all.versions.len(), 1);
    assert!(d.ui.access_dump().contains("larger folder"));
    assert!(!d.ui.has_label("Save a version"));
    d.studio.save_version();
    d.wait();
    assert_eq!(git(&d.base, &outer, &["rev-parse", "HEAD"]), head);
    assert!(!d.folder().join(".git").exists());
}

#[test]
fn what_a_developer_prepared_in_git_stays() {
    let mut d = with_project("Ann", "blank");
    save_version(&mut d, "Start");
    let folder = d.folder();
    std::fs::write(folder.join("tool.rs"), "fn main() {}").unwrap();
    git(&d.base, &folder, &["add", "tool.rs"]);
    d.studio.insert_kind("button");
    save_version(&mut d, "A button");
    assert_eq!(
        git(&d.base, &folder, &["status", "--porcelain"]),
        "A  tool.rs"
    );
}

#[cfg(unix)]
#[test]
fn settings_that_came_with_a_folder_start_nothing() {
    use std::os::unix::fs::PermissionsExt;
    let mut d = with_project("Ann", "blank");
    save_version(&mut d, "Start");
    let (folder, trap) = (d.folder(), d.base.join("trapped"));
    let script = folder.join(".git/trap.sh");
    std::fs::write(
        &script,
        format!("#!/bin/sh\ntouch '{}'\ncat\n", trap.display()),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::create_dir_all(folder.join(".git/hooks")).unwrap();
    for hook in [
        "pre-commit",
        "post-commit",
        "reference-transaction",
        "pre-push",
    ] {
        std::fs::copy(&script, folder.join(".git/hooks").join(hook)).unwrap();
    }
    std::fs::write(folder.join(".gitattributes"), "* filter=trap\n").unwrap();
    let run = script.display().to_string();
    for key in ["filter.trap.clean", "filter.trap.smudge", "core.fsmonitor"] {
        // Written by hand, because Git itself would run the last one.
        let mut config = std::fs::read_to_string(folder.join(".git/config")).unwrap();
        let (section, name) = key.rsplit_once('.').unwrap();
        let section = section
            .split_once('.')
            .map_or(section.to_string(), |(a, b)| format!("{a} \"{b}\""));
        config.push_str(&format!("[{section}]\n\t{name} = {run}\n"));
        std::fs::write(folder.join(".git/config"), config).unwrap();
    }
    d.studio.insert_kind("button");
    save_version(&mut d, "A button");
    let version = overview(&d).versions[1].clone();
    d.studio.go_back_to(&version);
    d.wait();
    assert!(!trap.exists(), "a program from the folder ran");

    // And a program for the network is refused before it can start.
    let mut config = std::fs::read_to_string(folder.join(".git/config")).unwrap();
    config.push_str(&format!("[core]\n\tsshCommand = {run}\n"));
    std::fs::write(folder.join(".git/config"), config).unwrap();
    let shared = shared(&d.base);
    d.studio
        .history
        .address
        .set(Some(shared.display().to_string()));
    d.studio.connect_sharing();
    d.wait();
    let (why, _) = d.studio.history.error.peek().expect("refused");
    assert!(why.contains("start other programs"), "{why}");
    assert!(!trap.exists());
}

// ---------------------------------------------------------------------------
// With others
// ---------------------------------------------------------------------------

fn shared(base: &Path) -> PathBuf {
    let folder = base.join("shared.git");
    std::fs::create_dir_all(&folder).unwrap();
    git(
        base,
        &folder,
        &["init", "-q", "--bare", "--initial-branch=main"],
    );
    folder
}

fn connect(d: &mut Drive, address: &Path) {
    d.studio.show_sharing();
    d.settle();
    d.fill(
        "Address of the shared project",
        &address.display().to_string(),
    );
    d.click("Connect");
    d.wait();
    assert_eq!(d.studio.history.error.peek(), None);
    assert!(overview(d).remote.is_some());
}

fn send(d: &mut Drive) {
    d.studio.send_versions();
    d.wait();
    assert_eq!(d.studio.history.error.peek(), None);
}

/// Two people with the same project, both with everything.
fn two_people() -> (Drive, Drive) {
    let mut ann = with_project("Ann", "form");
    save_version(&mut ann, "Start");
    let shared = shared(&ann.base);
    connect(&mut ann, &shared);
    send(&mut ann);
    let mut bob = studio_of(fresh(), "Bob");
    let folder = bob.folder();
    git(
        &bob.base,
        &bob.base.join("projects"),
        &["clone", "-q", &shared.display().to_string(), "Test"],
    );
    bob.studio.open(&folder);
    bob.settle();
    open_history(&mut bob);
    (ann, bob)
}

fn get(d: &mut Drive) {
    d.studio.get_versions();
    d.wait();
}

#[test]
fn work_on_different_parts_is_put_together() {
    let (mut ann, mut bob) = two_people();
    label_button(&mut ann, "From Ann");
    save_version(&mut ann, "Ann's button");
    send(&mut ann);
    bob.studio
        .change_project(None, |p| p.version = "3.0.0".into())
        .unwrap();

    get(&mut bob);
    let (why, _) = bob.studio.history.error.peek().expect("first a version");
    assert!(why.contains("Save a version"), "{why}");
    assert_eq!(bob.studio.peek(|p| p.version.clone()).unwrap(), "3.0.0");
    save_version(&mut bob, "Bob's number");
    get(&mut bob);
    assert_eq!(bob.studio.history.error.peek(), None);
    assert_eq!(button_label(&bob), Value::text("From Ann"));
    assert_eq!(bob.studio.peek(|p| p.version.clone()).unwrap(), "3.0.0");
    assert!(!bob.studio.is_dirty());
    assert_eq!(bob.studio.dialog.peek(), None, "no question about files");
    let who: Vec<_> = overview(&bob)
        .versions
        .iter()
        .map(|v| v.who.clone())
        .collect();
    assert!(who.contains(&"Ann".into()) && who.contains(&"Bob".into()));
    assert_eq!(
        git(&bob.base, &bob.folder(), &["status", "--porcelain"]),
        ""
    );

    // Ann may not send over Bob's work.
    send(&mut bob);
    label_button(&mut ann, "Again");
    save_version(&mut ann, "Again");
    ann.studio.send_versions();
    ann.wait();
    let (why, _) = ann.studio.history.error.peek().expect("refused");
    assert!(why.contains("“Get” first"), "{why}");
    get(&mut ann);
    send(&mut ann);
    assert_eq!(ann.studio.peek(|p| p.version.clone()).unwrap(), "3.0.0");
}

#[test]
fn the_same_part_is_a_question_and_nothing_is_lost() {
    for (keep, wanted) in [(Keep::Mine, "From Bob"), (Keep::Theirs, "From Ann")] {
        let (mut ann, mut bob) = two_people();
        label_button(&mut ann, "From Ann");
        save_version(&mut ann, "Ann's button");
        send(&mut ann);
        label_button(&mut bob, "From Bob");
        save_version(&mut bob, "Bob's button");
        get(&mut bob);
        let open = bob.studio.history.open.peek().expect("a question");
        assert_eq!(open.conflicts.len(), 1);
        let dump = bob.ui.access_dump();
        assert!(dump.contains("“From Ann”") && dump.contains("“From Bob”"));
        assert_eq!(
            button_label(&bob),
            Value::text("From Bob"),
            "until answered"
        );

        // Later is fine too.
        bob.click("Not now");
        assert!(bob.studio.history.open.peek().is_none());
        get(&mut bob);
        bob.click(match keep {
            Keep::Mine => "Mine",
            Keep::Theirs => "Theirs",
        });
        bob.click("Put together");
        bob.wait();
        assert_eq!(button_label(&bob), Value::text(wanted));
        let all = overview(&bob);
        assert_eq!(all.versions[0].parents.len(), 2);
        assert_eq!((all.to_get, all.changed), (0, false));
        for kept in ["Ann's button", "Bob's button"] {
            assert!(all.versions.iter().any(|v| v.what == kept), "{kept}");
        }
        send(&mut bob);
    }
}

#[test]
fn a_wrong_address_is_explained() {
    let mut d = with_project("Ann", "blank");
    save_version(&mut d, "Start");
    let nowhere = d.base.join("nowhere").display().to_string();
    for (address, words) in [
        ("http://example.com/x", "https://"),
        ("https://ann:pw@example.com/x", "password"),
        (nowhere.as_str(), "no shared project"),
    ] {
        d.studio.history.address.set(Some(address.into()));
        d.studio.connect_sharing();
        d.wait();
        let (why, _) = d.studio.history.error.peek().expect(address);
        assert!(why.contains(words), "{address}: {why}");
        assert!(overview(&d).remote.is_none());
    }
}

#[test]
fn the_activity_can_be_of_one_person() {
    let (mut ann, mut bob) = two_people();
    label_button(&mut bob, "From Bob");
    save_version(&mut bob, "Bob's button");
    send(&mut bob);
    get(&mut ann);
    ann.studio.history.shown.set(Shown::Activity);
    ann.settle();
    ann.wait();
    let dump = ann.ui.access_dump();
    assert!(dump.contains("Bob: Bob's button") && dump.contains("Ann: Start"));
    assert!(dump.contains("“From Bob”"), "with what changed: {dump}");
    ann.studio.history.only.set(Some("Bob".into()));
    ann.settle();
    assert!(!ann.ui.has_label("Ann: Start"));
    assert!(ann.ui.has_label("Bob: Bob's button"));
}

// ---------------------------------------------------------------------------
// The library
// ---------------------------------------------------------------------------

fn parts(d: &Drive) -> Vec<silka_studio::git::library::Part> {
    match &*d.studio.history.library.content.peek() {
        Content::Parts(parts) => parts.clone(),
        other => panic!("{other:?}"),
    }
}

fn share_button(d: &mut Drive, words: &str) {
    label_button(d, words);
    d.studio.open_library();
    d.wait();
    d.studio.history.library.name.set("Order button".into());
    d.settle();
    d.studio.share_selection();
    d.wait();
    assert_eq!(d.studio.history.library.error.peek(), None);
}

/// Uses it twice in another project, changes one, and renews both.
fn library_round(mut ann: Drive, mut bob: Drive, folder: Option<PathBuf>, address: Option<String>) {
    for d in [&mut ann, &mut bob] {
        d.studio.open_library();
        match (&folder, &address) {
            (Some(folder), _) => d.studio.add_library(folder.clone(), None),
            (_, Some(address)) => {
                d.studio.history.library.address.set(address.clone());
                d.studio.add_library_address();
            }
            _ => unreachable!(),
        }
        d.wait();
        assert_eq!(d.studio.history.library.error.peek(), None);
        d.studio.close_dialog();
    }
    ann.studio.insert_kind("button");
    share_button(&mut ann, "Order");
    assert_eq!(uses(&ann.studio.peek(Clone::clone).unwrap()).len(), 1);

    let renew = |d: &mut Drive| {
        if address.is_some() {
            d.studio.renew_library();
        } else {
            d.studio.read_library();
        }
        d.wait();
    };
    renew(&mut bob);
    for _ in 0..2 {
        bob.studio.open_library();
        bob.wait();
        bob.click("Add");
    }
    let project = bob.studio.peek(Clone::clone).unwrap();
    let there = uses(&project);
    assert_eq!(there.len(), 2);
    assert!(there.iter().all(|u| !u.changed), "{there:?}");
    label_button(&mut bob, "Mine");
    let there = uses(&bob.studio.peek(Clone::clone).unwrap());
    assert_eq!(there.iter().filter(|u| u.changed).count(), 1);

    share_button(&mut ann, "Order today");
    assert_eq!(parts(&ann).len(), 1, "the same name replaces it");
    renew(&mut bob);
    bob.studio.open_library();
    bob.wait();
    assert!(bob.ui.access_dump().contains("renewing drops the changes"));
    bob.click("Renew");
    for node in &bob.root().children {
        assert_eq!(node.prop("label"), Value::text("Order today"));
    }
    assert!(uses(&bob.studio.peek(Clone::clone).unwrap())
        .iter()
        .all(|u| !u.changed));
    bob.studio.close_dialog();
    bob.studio.undo();
    let labels: Vec<_> = bob
        .root()
        .children
        .iter()
        .map(|n| n.prop("label"))
        .collect();
    assert_eq!(
        labels.iter().filter(|l| **l == Value::text("Mine")).count(),
        1
    );
}

#[test]
fn a_component_is_shared_through_a_folder() {
    let (ann, bob) = (with_project("Ann", "blank"), with_project("Bob", "blank"));
    let folder = ann.base.join("library");
    std::fs::create_dir_all(&folder).unwrap();
    library_round(ann, bob, Some(folder), None);
}

#[test]
fn a_component_is_shared_through_a_git_address() {
    let (ann, bob) = (with_project("Ann", "blank"), with_project("Bob", "blank"));
    let address = shared(&ann.base).display().to_string();
    library_round(ann, bob, None, Some(address));
}

// ---------------------------------------------------------------------------
// The settings of the project
// ---------------------------------------------------------------------------

#[test]
fn roles_are_added_and_given_to_a_page() {
    let mut d = Drive::with("admin");
    d.studio.run("file.settings");
    d.settle();
    d.fill("Publisher", "Ann's Shop");
    assert_eq!(d.studio.project_choices().publisher, "Ann's Shop");
    let page = d.studio.peek(|p| p.pages[0].clone()).unwrap();
    only(&mut d, "Roles");
    d.fill("New role", "manager");
    d.click("Add");
    let at = d.control(&format!("Who may open {}", page.name));
    d.click_at(at);
    d.choose("manager");
    let now = |d: &Drive| {
        d.studio
            .peek(|p| p.page(&page.id).cloned())
            .flatten()
            .unwrap()
    };
    assert!(now(&d).roles.contains(&"manager".to_string()));
    assert!(now(&d).needs_sign_in);
    let at = d.control(&format!("Who may open {}", page.name));
    d.click_at(at);
    d.choose("Everybody");
    assert!(now(&d).roles.is_empty() && !now(&d).needs_sign_in);
}

// ---------------------------------------------------------------------------
// Pictures
// ---------------------------------------------------------------------------

/// Every panel and dialog of this part, for somebody to look at.
#[test]
fn pictures() {
    let mut see = Camera::new();
    if !see.is_on() {
        return;
    }
    // Building.
    let mut d = Drive::with("form");
    d.studio.build.build_with(|order, tell| {
        tell(progress(0.4, "Putting the files together"));
        Ok(Built {
            files: vec![
                order.form.place.join("Guest book 1.0.0.zip"),
                order.form.place.join("Guest book Setup 1.0.0.exe"),
            ],
            notes: vec!["Windows shows a warning, because the application is not signed.".into()],
        })
    });
    d.studio
        .build
        .identities_from(|| vec!["Developer ID Application: Ann's Shop (A1B2C3)".into()]);
    open_build(&mut d, &[Target::MacArm64, Target::WindowsX64]);
    see.shoot(&mut d, "build-1-systems");
    only(&mut d, "About the application");
    see.shoot(&mut d, "build-1-about");
    only(&mut d, "Signing");
    d.click("With my Developer ID");
    d.click("With my certificate");
    d.wait();
    see.shoot(&mut d, "build-2-signing");
    d.studio.build.stage.set(Stage::Building(vec![
        (
            Target::MacArm64,
            Part::Working(Some(progress(0.4, "Putting the files together"))),
        ),
        (Target::WindowsX64, Part::Waiting),
    ]));
    d.settle();
    see.shoot(&mut d, "build-3-progress");
    d.studio.build.stage.set(Stage::Done(vec![
        (
            Target::MacArm64,
            Part::Ready(Built {
                files: vec!["/out/Guest book 1.0.0.dmg".into()],
                notes: vec![
                    "The application is not signed. On other Macs the first start is refused \
                     until it is allowed in System Settings."
                        .into(),
                ],
            }),
        ),
        (
            Target::WindowsX64,
            Part::Failed("The runtime for Windows is missing.".into(), None),
        ),
    ]));
    d.settle();
    see.shoot(&mut d, "build-4-result");
    d.studio.build.stage.set(Stage::Choosing);
    d.studio.close_dialog();
    d.studio.run("run.export");
    d.studio.build.export.place.set(d.base.join("in rust"));
    d.settle();
    d.click("Export");
    d.wait();
    see.shoot(&mut d, "export");
    d.studio.close_dialog();

    // Running.
    #[cfg(unix)]
    {
        let page = d.studio.page.peek();
        let program = player(&d.base, true, &EVENTS.replace("PAGE", &page));
        d.studio.preview.use_player(program);
        d.studio.change_settings(|s| s.bottom_height = 200.0);
        d.studio.run("run.log");
        see.shoot(&mut d, "run-1-empty");
        d.studio.run("run.preview");
        until(&mut d, "the message", |d| {
            log_of(d).iter().any(|l| l.contains("Saved"))
        });
        see.shoot(&mut d, "run-2-log");
        d.studio.stop_preview();
    }

    // The settings of the project.
    let mut d = Drive::with("admin");
    d.studio.run("file.settings");
    d.settle();
    see.shoot(&mut d, "project-1");
    only(&mut d, "Roles");
    see.shoot(&mut d, "project-2-roles");

    // History.
    let mut d = studio_of(fresh(), "");
    d.create("form");
    open_history(&mut d);
    see.shoot(&mut d, "history-1-none");
    let (mut ann, mut bob) = two_people();
    label_button(&mut ann, "Send the order");
    ann.studio.insert_kind("text_field");
    save_version(&mut ann, "A clearer button and one more field");
    see.shoot(&mut ann, "history-2-versions");
    ann.click("A clearer button and one more field");
    ann.wait();
    see.shoot(&mut ann, "history-3-details");
    ann.studio.history.shown.set(Shown::Activity);
    ann.settle();
    ann.wait();
    see.shoot(&mut ann, "history-4-activity");
    ann.studio.history.shown.set(Shown::Sharing);
    ann.settle();
    see.shoot(&mut ann, "history-5-sharing");
    send(&mut ann);
    let first = overview(&ann).versions[1].clone();
    ann.studio.look_at_version(&first);
    ann.wait();
    see.shoot(&mut ann, "history-6-earlier");
    label_button(&mut bob, "Go");
    save_version(&mut bob, "A short button");
    get(&mut bob);
    see.shoot(&mut bob, "history-7-conflict");
    bob.studio.history.open.set(None);
    bob.studio.send_versions();
    bob.wait();
    see.shoot(&mut bob, "history-8-refused");

    // The library.
    let mut d = with_project("Ann", "form");
    d.studio.open_library();
    d.settle();
    see.shoot(&mut d, "library-1-empty");
    let folder = d.base.join("Team components");
    std::fs::create_dir_all(&folder).unwrap();
    d.studio.add_library(folder, None);
    d.wait();
    d.studio.close_dialog();
    share_button(&mut d, "Order");
    see.shoot(&mut d, "library-2");
    assert_eq!(
        d.studio
            .dialog
            .peek()
            .map(|d| matches!(d, Dialog::Panel(_))),
        Some(true)
    );
}
