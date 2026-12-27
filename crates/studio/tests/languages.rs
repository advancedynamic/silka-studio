//! An application in more than one language.

mod common;

use common::{Camera, Drive};
use silka::core::input::NamedKey;
use studio_model::Value;

fn translation(d: &Drive, text: &str) -> Option<String> {
    d.studio
        .peek(|p| p.languages.other("id")?.texts.get(text).cloned())
        .flatten()
}

#[test]
fn an_application_is_translated() {
    let mut camera = Camera::new();
    let mut d = Drive::with("form");
    assert!(d.studio.run("file.languages"));
    d.settle();
    camera.shoot(&mut d, "languages-1-none");
    d.click("Add a language");
    d.choose("Indonesian");
    d.settle();
    assert!(d.ui.access_dump().contains("still to translate"));

    let page = d.studio.peek(|p| p.pages[0].name.clone()).unwrap();
    d.fill(&format!("Indonesian for {page}"), "Beranda");
    assert_eq!(translation(&d, &page).as_deref(), Some("Beranda"));
    camera.shoot(&mut d, "languages-2-table");
    let before = d.ui.access_tree().entries().len();
    let at = d.control("Only what is missing");
    d.click_at(at);
    d.settle();
    assert!(!d.ui.has_label(&format!("Indonesian for {page}")));
    assert!(d.ui.access_tree().entries().len() < before);
    d.click("Done");

    // The page in the other language, and a text typed where it stands.
    let button = d.first("button");
    d.studio.select(vec![button.id.clone()]);
    d.studio
        .set_prop("label", Some(Value::text("Send")), false)
        .unwrap();
    d.settle();
    d.click("Language of the page");
    d.choose("Indonesian");
    d.settle();
    d.fill("Indonesian for Send", "Kirim");
    assert_eq!(translation(&d, "Send").as_deref(), Some("Kirim"));
    assert_eq!(d.node(&button.id).prop("label"), Value::text("Send"));
    camera.shoot(&mut d, "languages-3-page");

    let at = d.on_canvas(&button.id).center();
    d.double_click(at);
    d.type_text(" sekarang");
    d.key(NamedKey::Enter);
    d.settle();
    let typed = translation(&d, "Send").unwrap();
    assert!(typed.contains("sekarang"), "{typed}");
    assert_eq!(d.node(&button.id).prop("label"), Value::text("Send"));

    // A corrected original keeps its translation, and undo brings both back.
    d.studio
        .set_prop("label", Some(Value::text("Send it")), false)
        .unwrap();
    d.settle();
    assert_eq!(translation(&d, "Send it"), Some(typed.clone()));
    d.studio.undo();
    d.settle();
    assert_eq!(translation(&d, "Send"), Some(typed));

    // What is missing is a warning, and leads back to the dialog.
    d.wait();
    let found = d.studio.found.peek();
    let warning = found
        .iter()
        .find(|p| p.message.contains("not translated into Indonesian"))
        .unwrap()
        .clone();
    d.studio.show_problem(&warning);
    d.settle();
    assert!(d.ui.has_label("Languages and translations"));
    d.click("Done");

    // Files of the project.
    assert!(d.studio.save());
    d.wait();
    assert!(d.folder().join("languages/id.json").is_file());
}
