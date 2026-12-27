//! Pictures of the templates, to look at.

mod common;

use common::{template, Window};
use studio_model::Appearance;

#[test]
fn the_templates_in_light_and_dark() {
    for (key, page) in [
        ("blank", None),
        ("form", None),
        ("form", Some("answers")),
        ("dashboard", None),
        ("admin", None),
        ("admin", Some("overview")),
        ("admin", Some("customers")),
        ("admin", Some("team")),
        ("admin", Some("account")),
    ] {
        for (appearance, look) in [(Appearance::Light, "light"), (Appearance::Dark, "dark")] {
            let mut project = template(key);
            project.theme.appearance = appearance;
            if let Some(page) = page {
                project.start_page = page.into();
                for page in &mut project.pages {
                    page.needs_sign_in = false;
                    page.roles.clear();
                }
            }
            let mut window = Window::new(project);
            // Every formula of a template works, and every component is drawn.
            for problem in ["does not work", "cannot be shown", "There is no function"] {
                window.expect_not(problem);
            }
            window.picture(&format!("{key}-{}-{look}", page.unwrap_or("start")));
        }
    }
}
