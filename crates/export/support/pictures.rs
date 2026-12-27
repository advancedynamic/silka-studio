//! The pictures of the project.

use std::cell::RefCell;
use std::collections::HashMap;

use silka::paint::ImageId;
use silka::platform::RgbaImage;
use silka::prelude::*;
use silka::widgets::{active_images, ImageFit};

thread_local! {
    /// A picture is decoded the first time it is shown.
    static READY: RefCell<HashMap<String, Option<ImageId>>> = RefCell::new(HashMap::new());
}

/// A picture by its path, such as `assets/logo.png`. The description is for
/// people who cannot see it, and is shown when the picture is missing.
pub fn picture(path: &str, description: &str, fit: ImageFit) -> View {
    let ready = READY.with_borrow(|ready| ready.get(path).copied());
    let id = ready.unwrap_or_else(|| {
        let id = crate::assets::find(path).and_then(decode);
        READY.with_borrow_mut(|ready| ready.insert(path.to_string(), id));
        id
    });
    match id {
        None => center(text(description).text_color(ColorToken::SecondaryLabel)).into(),
        Some(id) if description.is_empty() => image(id).fit(fit).decorative().into(),
        Some(id) => image(id).fit(fit).label(description).into(),
    }
}

fn decode(png: &[u8]) -> Option<ImageId> {
    let picture = RgbaImage::from_png(png).ok()?;
    active_images().insert_rgba(picture.width(), picture.height(), picture.rgba())
}
