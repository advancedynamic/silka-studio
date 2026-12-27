//! Exported projects compile without a warning, are laid out like rustfmt
//! does it, and work.

#[path = "common/build.rs"]
mod build;
mod common;

use build::{check, drive, exported, options, Folder};
use studio_model::templates::{admin, blank, dashboard, form};
use studio_model::{Encryption, OAuth, SourceKind};

#[test]
#[ignore = "compiles silka and an application, which takes minutes; run it with -- --ignored"]
fn the_blank_template() {
    let folder = Folder::new("blank");
    exported(&blank("My blank"), &folder, "out");
    check(&folder.join("out"));
}

#[test]
#[ignore = "compiles silka and an application, which takes minutes; run it with -- --ignored"]
fn the_form_template() {
    let folder = Folder::new("form");
    exported(&form("My form"), &folder, "out");
    drive(&folder.join("out"), include_str!("drive/form.rs"));
}

#[test]
#[ignore = "compiles silka and an application, which takes minutes; run it with -- --ignored"]
fn the_dashboard_template() {
    let folder = Folder::new("dashboard");
    exported(&dashboard("My dashboard"), &folder, "out");
    drive(&folder.join("out"), include_str!("drive/dashboard.rs"));
}

#[test]
#[ignore = "compiles silka and an application, which takes minutes; run it with -- --ignored"]
fn the_admin_template() {
    let folder = Folder::new("admin");
    exported(&admin("My admin"), &folder, "out");
    drive(&folder.join("out"), include_str!("drive/admin.rs"));
}

/// A red point.
const PNG: &[u8] = &[
    0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0, 0,
    1, 0, 0, 0, 1, 8, 2, 0, 0, 0, 0x90, 0x77, 0x53, 0xde, 0, 0, 0, 12, b'I', b'D', b'A', b'T',
    0x78, 0x9c, 0x63, 0xf8, 0xcf, 0xc0, 0, 0, 3, 1, 1, 0, 0xc9, 0xfe, 0x92, 0xef, 0, 0, 0, 0, b'I',
    b'E', b'N', b'D', 0xae, 0x42, 0x60, 0x82,
];

#[test]
#[ignore = "compiles silka and every component with every action, which takes minutes; run it with -- --ignored"]
fn every_component_and_every_action() {
    let folder = Folder::new("everything");
    let project = folder.join("project");
    std::fs::create_dir_all(project.join("assets")).unwrap();
    std::fs::write(project.join("assets/logo.png"), PNG).unwrap();
    std::fs::write(project.join("assets/ca.pem"), "a certificate").unwrap();
    let out = folder.join("out");
    let mut everything = common::everything();
    for source in &mut everything.sources {
        if let SourceKind::Database(base) = &mut source.kind {
            base.encryption = Encryption::ServerCertificate("assets/ca.pem".into());
        }
    }
    let report = studio_export::export(&everything, &project, &out, &options()).unwrap();
    assert!(
        !report
            .todos
            .iter()
            .any(|todo| todo.message.contains("missing")),
        "{:#?}",
        report.todos
    );
    assert_eq!(std::fs::read(out.join("assets/logo.png")).unwrap(), PNG);
    check(&out);
}

#[test]
#[ignore = "compiles silka and an application, which takes minutes; run it with -- --ignored"]
fn signing_in_with_the_browser() {
    let folder = Folder::new("browser");
    let mut project = common::everything();
    // One page is enough: what counts is around it.
    let page = project.sign_in.as_ref().expect("it has one").page.clone();
    project.pages.retain(|one| one.id == page);
    project.start_page = page;
    let sign_in = project.sign_in.as_mut().expect("it has one");
    let mut oauth = OAuth::new(
        "https://login.example.com/start",
        "https://login.example.com/token",
        "app",
    );
    oauth.scopes = "read write".into();
    sign_in.oauth = Some(oauth);
    exported(&project, &folder, "with_person");
    check(&folder.join("with_person"));
    let sign_in = project.sign_in.as_mut().expect("it has one");
    sign_in.operation.clear();
    exported(&project, &folder, "alone");
    check(&folder.join("alone"));
}

#[test]
#[ignore = "compiles silka and an application, which takes minutes; run it with -- --ignored"]
fn difficult_names() {
    let folder = Folder::new("names");
    exported(&common::difficult_names(), &folder, "out");
    check(&folder.join("out"));
}
