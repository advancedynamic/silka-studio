//! Builds real applications for the Mac and lets the programs of macOS judge
//! them. The player is a small program that finds and opens the project.
#![cfg(target_os = "macos")]

mod common;

use std::fs;
use std::path::Path;
use std::process::Command;

use common::{output, project, run, tiny_player, Folder};
use studio_package::{build_with, Options, Output, Runtimes, Target};

fn here() -> Target {
    Target::current().expect("a Mac")
}

/// The volume of the test, detached again also when the test fails.
struct Volume<'a>(&'a Path);

impl Drop for Volume<'_> {
    fn drop(&mut self) {
        // Only the mount point this test has made itself.
        let _ = Command::new("hdiutil")
            .args(["detach", "-force", "-quiet"])
            .arg(self.0)
            .status();
    }
}

#[test]
fn an_app_and_a_disk_image_that_macos_accepts() {
    let work = Folder::new("mac");
    project(&work.join("project"), "Kopi é & Teh");
    let mut targets = vec![Target::MacArm64, Target::MacX64];
    // The other processor needs its Rust target, which not every Mac has.
    targets.retain(|target| tiny_player(*target, &work.join("players")) || *target != here());
    targets.retain(|target| work.join("players").join(target.key()).is_dir());
    assert!(targets.contains(&here()));

    for target in targets {
        let options = Options {
            publisher: Some("Toko <A>".into()),
            ..Options::default()
        };
        let out = work.join("out");
        let built = build_with(
            &work.join("project"),
            target,
            &[Output::MacApp, Output::MacDmg],
            &Runtimes::in_folder(work.join("players")),
            &out,
            &options,
            &|_| {},
        )
        .unwrap();
        let [app, image] = built.files.as_slice() else {
            panic!("{built:?}");
        };
        assert!(app.ends_with(format!("{}/Kopi é & Teh.app", target.key())));
        look_at_app(app, target, &work.join(format!("{target}-icons.iconset")));

        run(Command::new("hdiutil").arg("verify").arg(image));
        let mount = work.join(format!("{target}-volume"));
        fs::create_dir(&mount).unwrap();
        run(Command::new("hdiutil")
            .args(["attach", "-nobrowse", "-readonly", "-mountpoint"])
            .args([&mount, image]));
        let volume = Volume(&mount);
        assert_eq!(
            fs::read_link(mount.join("Applications")).unwrap(),
            Path::new("/Applications")
        );
        let inside = mount.join("Kopi é & Teh.app");
        run(Command::new("codesign")
            .args(["--verify", "--deep", "--strict"])
            .arg(&inside));
        start(&inside, target);
        drop(volume);
        assert!(!mount.join("Applications").exists(), "still attached");
    }
}

fn look_at_app(app: &Path, target: Target, icons: &Path) {
    let plist = app.join("Contents/Info.plist");
    run(Command::new("plutil").arg("-lint").arg(&plist));
    for (key, expected) in [
        ("CFBundleName", "Kopi é & Teh"),
        ("CFBundleIdentifier", "com.mycompany.shop"),
        ("CFBundleShortVersionString", "1.2.3"),
        ("NSHumanReadableCopyright", "Toko <A>"),
        ("LSMinimumSystemVersion", "11.0"),
    ] {
        let value = output(
            Command::new("plutil")
                .args(["-extract", key, "raw", "-o", "-"])
                .arg(&plist),
        );
        assert_eq!(value.trim_end(), expected, "{key}");
    }

    run(Command::new("iconutil")
        .args(["-c", "iconset", "-o"])
        .arg(icons)
        .arg(app.join("Contents/Resources/AppIcon.icns")));
    assert!(icons.join("icon_512x512@2x.png").is_file());

    run(Command::new("codesign")
        .args(["--verify", "--deep", "--strict"])
        .arg(app));
    start(app, target);

    // The signature covers the project: a changed one is noticed.
    let copy = icons.with_extension("app");
    run(Command::new("cp").arg("-R").arg(app).arg(&copy));
    let pack = copy.join("Contents/Resources/project.pack");
    let mut bytes = fs::read(&pack).unwrap();
    bytes[100] ^= 1;
    fs::write(&pack, bytes).unwrap();
    let changed = Command::new("codesign")
        .args(["--verify", "--deep", "--strict"])
        .arg(&copy)
        .output()
        .unwrap();
    assert!(!changed.status.success());
}

fn start(app: &Path, target: Target) {
    // The other processor is only checked, because it may need Rosetta.
    if target == here() {
        let program = app.join("Contents/MacOS/kopi-teh");
        assert_eq!(output(&mut Command::new(program)), "SILKAPK1\n");
    }
}

#[test]
fn building_again_replaces_the_app_and_gives_the_same_files() {
    let work = Folder::new("mac-again");
    project(&work.join("project"), "Shop");
    assert!(tiny_player(here(), &work.join("players")));
    let build = || {
        let built = build_with(
            &work.join("project"),
            here(),
            &[Output::MacApp],
            &Runtimes::in_folder(work.join("players")),
            &work.join("out"),
            &Options::default(),
            &|_| {},
        )
        .unwrap();
        built.files[0].clone()
    };
    let app = build();
    let first = work.join("first.app");
    run(Command::new("cp").arg("-R").arg(&app).arg(&first));
    fs::write(app.join("Contents/left over"), b"").unwrap();
    assert_eq!(build(), app);
    // Also the signature, because it has no time in it.
    run(Command::new("diff").arg("-r").arg(&first).arg(&app));
}
