//! Colors, fonts and sizes by the names a project uses, and the components
//! that only show something.

use std::rc::Rc;

use silka::core::view::{fixed, item, pad};
use silka::paint::{Color, Corners, Insets};
use silka::prelude::*;
use silka::widgets::image::ImageFit;
use silka::widgets::{active_images, BadgeVariant};
use studio_model::{Layout, Size};

use super::{number_of, text_of};
use crate::parts::Part;
use crate::session::{Picture, Place, Session};

/// A color of the theme by its name, or `#RRGGBB`.
pub(super) fn color(name: &str) -> Option<Color> {
    let t = active_theme();
    let token = ColorToken::ALL.iter().find(|token| token.name() == name);
    token
        .map(|token| t.color_of(*token))
        .or_else(|| studio_model::style::parse_hex(name).map(Color::hexa))
}

pub(super) fn radius(name: &str) -> Option<Corners> {
    let token = RadiusToken::ALL.iter().find(|token| token.name() == name)?;
    Some(active_theme().corners_of(*token))
}

pub(super) fn font(name: &str) -> FontToken {
    FontToken::ALL
        .iter()
        .find(|token| token.name() == name)
        .copied()
        .unwrap_or(FontToken::Body)
}

pub(super) fn icon_named(name: &str) -> Option<IconName> {
    IconName::ALL
        .iter()
        .find(|icon| icon.name() == name)
        .copied()
}

pub(super) fn insets(layout: &Layout) -> Insets {
    let t = active_theme();
    let steps = |steps: f64| t.space(steps.max(0.0) as f32);
    let edges = layout.padding;
    Insets {
        top: steps(edges.top),
        right: steps(edges.right),
        bottom: steps(edges.bottom),
        left: steps(edges.left),
    }
}

pub(super) fn label_text(content: &str, font: FontToken, ink: ColorToken) -> View {
    text(content).font(font).text_color(ink).into()
}

/// A box that says why something cannot be seen.
pub(super) fn notice_box(message: &str) -> View {
    let t = active_theme();
    pad(
        Insets::all(t.space(3.0)),
        label_text(message, FontToken::Footnote, ColorToken::SecondaryLabel),
    )
    .background(t.color_of(ColorToken::SurfaceSunken))
    .border(1.0, t.color_of(ColorToken::Separator))
    .corners(t.corners_of(RadiusToken::Md))
    .into()
}

/// What an empty container shows on the canvas.
pub(super) fn drop_here(part: &Part) -> View {
    let t = active_theme();
    let title = part.spec.map_or("", |spec| spec.title);
    if part.kind == "page" {
        return pad(
            Insets::all(t.space(8.0)),
            center(label_text(
                "Drop a component here",
                FontToken::Body,
                ColorToken::TertiaryLabel,
            )),
        )
        .into();
    }
    pad(
        Insets::symmetric(t.space(3.0), t.space(2.0)),
        center(label_text(
            title,
            FontToken::Footnote,
            ColorToken::TertiaryLabel,
        )),
    )
    .background(t.color_of(ColorToken::SurfaceHover))
    .corners(t.corners_of(RadiusToken::Sm))
    .into()
}

pub(super) fn badge_of(content: &str, tone: &str, variant: &str) -> View {
    badge(content)
        .tone(match tone {
            "accent" => BadgeTone::Accent,
            "success" => BadgeTone::Success,
            "warning" => BadgeTone::Warning,
            "danger" => BadgeTone::Danger,
            _ => BadgeTone::Neutral,
        })
        .variant(match variant {
            "solid" => BadgeVariant::Solid,
            "outline" => BadgeVariant::Outline,
            _ => BadgeVariant::Soft,
        })
        .into()
}

pub(super) fn button_variant_of(name: &str) -> ButtonVariant {
    match name {
        "secondary" => ButtonVariant::Secondary,
        "ghost" => ButtonVariant::Ghost,
        "destructive" => ButtonVariant::Destructive,
        "link" => ButtonVariant::Link,
        _ => ButtonVariant::Primary,
    }
}

/// Progress bar, spinner and notice.
pub(super) fn feedback(session: &Session, part: &Rc<Part>, place: &Place) -> View {
    let t = active_theme();
    let label = text_of(session, part, place, "label");
    match part.kind.as_str() {
        "progress" => {
            let value = number_of(session, part, place, "value");
            let share = value.unwrap_or(0.0).clamp(0.0, 100.0) as f32 / 100.0;
            let mut bar = progress_bar(share).label(label.clone());
            // On the canvas nothing moves by itself.
            if value.is_none() && !session.is_design() {
                bar = bar.indeterminate();
            }
            let mut head = vec![item(label_text(
                &label,
                FontToken::Subheadline,
                ColorToken::Label,
            ))
            .grow(1.0)
            .shrink(1.0)
            .into()];
            if value.is_some() {
                head.push(label_text(
                    &format!("{:.0}%", share * 100.0),
                    FontToken::Subheadline,
                    ColorToken::SecondaryLabel,
                ));
            }
            if label.is_empty() {
                return bar.into();
            }
            column([View::from(row(head).spacing(t.space(2.0))), bar.into()])
                .cross(CrossAlign::Stretch)
                .spacing(t.space(1.5))
                .into()
        }
        "spinner" => {
            let size = match text_of(session, part, place, "size").as_str() {
                "sm" => SpaceToken::S4,
                "lg" => SpaceToken::S8,
                _ => SpaceToken::S6,
            };
            spinner(&label, size, session.is_design())
        }
        _ => {
            let title = text_of(session, part, place, "title");
            let content = text_of(session, part, place, "text");
            // The first line of a notice is its title.
            let (title, content) = if title.is_empty() {
                (content, String::new())
            } else {
                (title, content)
            };
            let mut notice =
                banner(title).tone(match text_of(session, part, place, "tone").as_str() {
                    "success" => ToastTone::Success,
                    "warning" => ToastTone::Warning,
                    "error" => ToastTone::Error,
                    _ => ToastTone::Info,
                });
            if !content.is_empty() {
                notice = notice.message(content);
            }
            notice.into()
        }
    }
}

pub(super) fn spinner(label: &str, size: SpaceToken, still: bool) -> View {
    let t = active_theme();
    let circle = progress_circle(0.3)
        .diameter(size)
        .label(if label.is_empty() { "Loading" } else { label });
    let circle: View = if still {
        circle.into()
    } else {
        circle.indeterminate().into()
    };
    if label.is_empty() {
        return circle;
    }
    row([
        circle,
        label_text(label, FontToken::Body, ColorToken::SecondaryLabel),
    ])
    .spacing(t.space(2.0))
    .cross(CrossAlign::Center)
    .into()
}

pub(super) fn icon_view(session: &Session, part: &Rc<Part>, place: &Place) -> View {
    let name = text_of(session, part, place, "icon");
    let Some(name) = icon_named(&name) else {
        return if session.is_design() {
            notice_box("Choose an icon")
        } else {
            fixed(0.0, 0.0).into()
        };
    };
    let size = number_of(session, part, place, "size").unwrap_or(24.0);
    let ink = color(&text_of(session, part, place, "color"));
    let label = text_of(session, part, place, "label");
    let picture = icon(name)
        .size_raw(size.clamp(4.0, 512.0) as f32)
        .color_raw(ink.unwrap_or(active_theme().color.label));
    if label.is_empty() {
        picture.decorative().into()
    } else {
        picture.label(label).into()
    }
}

/// The widest a picture gets when nobody says how large it should be.
const LARGEST: f32 = 480.0;

pub(super) fn image_view(session: &Session, part: &Rc<Part>, place: &Place) -> View {
    let path = text_of(session, part, place, "image");
    if path.is_empty() {
        return if session.is_design() {
            notice_box("Choose a picture")
        } else {
            fixed(0.0, 0.0).into()
        };
    }
    let Some(picture) = session.picture(&path) else {
        return notice_box("This picture cannot be shown. Use a PNG file.");
    };
    let description = text_of(session, part, place, "description");
    let view = image(picture.id).fit(match text_of(session, part, place, "fit").as_str() {
        "cover" => ImageFit::Cover,
        "fill" => ImageFit::Fill,
        "none" => ImageFit::None,
        _ => ImageFit::Contain,
    });
    let view = if description.is_empty() {
        view.decorative()
    } else {
        view.label(description)
    };
    let ratio = picture.width / picture.height.max(1.0);
    match (part.layout.width, part.layout.height) {
        (Size::Hug, Size::Hug) => {
            let width = picture.width.min(LARGEST);
            view.size(width, width / ratio).into()
        }
        (_, Size::Hug) => aspect_ratio(ratio, view.expand()).into(),
        (Size::Hug, Size::Fixed(height)) => {
            let height = height.max(1.0) as f32;
            view.size(height * ratio, height).into()
        }
        _ => view.expand().into(),
    }
}

impl Session {
    /// A picture of the project, read once.
    pub(crate) fn picture(&self, path: &str) -> Option<Picture> {
        let loaded = self.project();
        if let Some(known) = self.0.pictures.borrow().get(path) {
            return *known;
        }
        let picture = loaded.asset(path).and_then(|bytes| {
            let pixels = silka::platform::RgbaImage::from_png(&bytes).ok()?;
            let id = active_images().insert_rgba(pixels.width(), pixels.height(), pixels.rgba())?;
            Some(Picture {
                id,
                width: pixels.width() as f32,
                height: pixels.height() as f32,
            })
        });
        self.0.pictures.borrow_mut().insert(path.into(), picture);
        picture
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use silka::theme::{Appearance, Preset};
    use studio_model::style;

    /// The model cannot depend on silka, so it has a copy of these names.
    #[test]
    fn the_names_of_the_model_are_those_of_silka() {
        let names = |all: Vec<&'static str>| all;
        assert_eq!(
            names(style::COLORS.iter().map(|color| color.token).collect()),
            names(ColorToken::ALL.iter().map(|token| token.name()).collect())
        );
        for (index, (preset, appearance)) in [
            (Preset::Cupertino, Appearance::Light),
            (Preset::Cupertino, Appearance::Dark),
            (Preset::Tailwind, Appearance::Light),
            (Preset::Tailwind, Appearance::Dark),
        ]
        .into_iter()
        .enumerate()
        {
            let theme = Theme::new(preset, appearance);
            for (known, token) in style::COLORS.iter().zip(ColorToken::ALL) {
                let there = theme.color_of(token);
                let copy = Color::hexa(known.rgba[index]);
                let same = [
                    (there.r, copy.r),
                    (there.g, copy.g),
                    (there.b, copy.b),
                    (there.a, copy.a),
                ]
                .iter()
                .all(|(a, b)| (a - b).abs() < 0.01);
                assert!(
                    same,
                    "{} in {preset:?} {appearance:?}: {there:?}",
                    known.token
                );
            }
        }
        assert_eq!(
            style::ICONS.to_vec(),
            IconName::ALL
                .iter()
                .map(|icon| icon.name())
                .collect::<Vec<_>>()
        );
        assert_eq!(
            style::RADII
                .iter()
                .map(|radius| radius.0)
                .collect::<Vec<_>>(),
            RadiusToken::ALL
                .iter()
                .map(|token| token.name())
                .collect::<Vec<_>>()
        );
        let theme = Theme::new(Preset::Cupertino, Appearance::Light);
        let steps: Vec<f64> = SpaceToken::ALL
            .iter()
            .filter(|token| **token != SpaceToken::Px)
            .map(|token| f64::from(theme.space_of(*token)) / style::STEP_POINTS)
            .collect();
        assert_eq!(style::SPACE_STEPS.to_vec(), steps);
    }
}
