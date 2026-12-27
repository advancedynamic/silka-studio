//! Typing a text where it stands on the page.

use silka::core::input::NamedKey;
use silka::core::view::{pad, with_theme};
use silka::paint::{Insets, Rect};
use silka::prelude::*;
use studio_model::catalog::{self, Editor};
use studio_model::document::{Node, NodeId, Value};
use studio_model::editor::Edit;
use studio_model::language::has_words;

use crate::area::area;
use crate::kit::*;
use crate::studio::Studio;

/// The text that is being typed on the page.
#[derive(Debug, Clone, PartialEq)]
pub struct Writing {
    pub node: NodeId,
    key: &'static str,
    title: &'static str,
    long: bool,
    /// About as large as the letters it replaces.
    letters: Option<f32>,
    /// Where it stands on the page as it was when the typing began, without
    /// zoom.
    at: Rect,
}

/// The name and the tag of the field.
const FIELD: &str = "canvas text";

/// The property that is the text of a component.
fn text_prop(node: &Node) -> Option<(&'static str, &'static str, bool)> {
    let spec = catalog::component(&node.kind)?;
    ["text", "label", "title"].iter().find_map(|key| {
        let prop = spec.prop(key)?;
        match prop.editor {
            Editor::Text => Some((prop.key, prop.title, false)),
            Editor::LongText => Some((prop.key, prop.title, true)),
            _ => None,
        }
    })
}

/// Whether the text is all there is, and not a line at the top.
fn is_all_text(kind: &str) -> bool {
    matches!(kind, "text" | "heading" | "button" | "badge" | "link")
}

impl Studio {
    pub(crate) fn can_write(&self, id: &str) -> bool {
        self.peek_page(|_, page| {
            let node = page.root.find(id)?;
            let (key, ..) = text_prop(node)?;
            // A formula is changed where its names can be looked up.
            (!matches!(node.prop(key), Value::Formula(_))).then_some(())
        })
        .flatten()
        .is_some()
    }

    /// Lets the text of a component be typed on the page; false when it has
    /// none.
    pub(crate) fn write_in(&self, id: &str) -> bool {
        if !self.can_write(id) {
            return false;
        }
        let Some(rect) = self.surface.rect(id) else {
            return false;
        };
        let zoom = self.zoom.peek();
        let begun = self.peek_page(|_, page| {
            let node = page.root.find(id)?;
            let (key, title, long) = text_prop(node)?;
            let height = rect.size.height / zoom;
            Some(Writing {
                node: node.id.clone(),
                key,
                title,
                long,
                letters: (node.kind == "heading").then_some(height / 1.3),
                at: Rect::new(
                    rect.min_x() / zoom,
                    rect.min_y() / zoom,
                    rect.size.width / zoom,
                    if is_all_text(&node.kind) {
                        height
                    } else {
                        height.min(24.0)
                    },
                ),
            })
        });
        let Some(begun) = begun.flatten() else {
            return false;
        };
        self.finish_typing();
        self.select(vec![begun.node.clone()]);
        self.draft.set(None);
        self.canvas.writing.set(Some(begun));
        self.focus_on(FIELD);
        true
    }

    pub(super) fn stop_writing(&self) {
        if self.canvas.writing.peek_with(Option::is_some) {
            self.canvas.writing.set(None);
            self.finish_typing();
        }
    }

    /// The field over the text that is being typed.
    pub(super) fn writer(&self) -> View {
        let Some(at) = self.canvas.writing.get() else {
            return gap(0.0, 0.0);
        };
        let selected = self.selection.with(|s| *s == [at.node.clone()]);
        // Somebody went on in the panel at the right.
        let elsewhere = self
            .draft
            .with(|d| d.as_ref().is_some_and(|d| d.field != FIELD));
        let saved = self.read_page(|_, page| page.root.find(&at.node).map(|n| n.prop(at.key)));
        let (Some(written), true, false) = (saved.flatten(), selected, elsewhere) else {
            self.canvas.writing.set(None);
            return gap(0.0, 0.0);
        };
        let zoom = self.zoom.get();
        let written = written.to_text();
        // While the page is shown in another language, the translation is typed.
        let language = self.shown_language().filter(|_| has_words(&written));
        let translated = language.as_ref().and_then(|code| {
            self.read(|p| Some(p.languages.other(code)?.translation(&written)?.to_string()))
                .flatten()
        });
        let saved = translated.unwrap_or_else(|| written.clone());
        let (shown, _) = self.draft_of(FIELD, saved);
        let theme = self.project_theme();
        let (typing, done, escape) = (self.clone(), self.clone(), self.clone());
        let (node, key) = (at.node.clone(), at.key);
        let change = move |text: &str| {
            typing.typed(FIELD, text, || {
                if let Some(code) = &language {
                    return typing.translate(FIELD, code, &written, text);
                }
                typing.edit_typing(
                    FIELD,
                    "Change text",
                    vec![Edit::SetProp {
                        page: typing.page.peek(),
                        node: node.clone(),
                        key: key.into(),
                        value: Value::text(text),
                    }],
                )
            });
        };
        let letters = at.letters.unwrap_or(theme.typography.body.size);
        let size = (letters.min(34.0) * zoom).max(9.0);
        let (width, height) = (
            (at.at.size.width * zoom).max(140.0),
            (at.at.size.height * zoom).max(size * 1.4 + 4.0),
        );
        let field: View = with_theme(theme, || {
            let style = silka::text::TextStyle::new().size(size);
            let finish = move |_: &str| {
                done.stop_writing();
                done.focus_on("canvas");
            };
            if at.long {
                text_area(shown)
                    .label(at.title)
                    .style(style)
                    .padding(Insets::symmetric(4.0, 2.0))
                    .corners(theme.corners(3.0))
                    .auto_grow(1, 12)
                    .on_change(change)
                    .on_submit(finish)
                    .into()
            } else {
                text_field(shown)
                    .label(at.title)
                    .style(style)
                    .min_height(height)
                    .padding(Insets::symmetric(4.0, 1.0))
                    .corners(theme.corners(3.0))
                    .on_change(change)
                    .on_submit(finish)
                    .into()
            }
        });
        let field = area("", silka::core::view::tagged(FIELD, field))
            .role(silka::core::access::AccessRole::Container)
            .focusable(false)
            .quiet()
            .on_key(move |key| {
                let ends = key.code.is(NamedKey::Escape);
                if ends {
                    escape.stop_writing();
                    escape.focus_on("canvas");
                }
                ends
            });
        pad(
            edges(at.at.min_y() * zoom, 0.0, 0.0, at.at.min_x() * zoom),
            wide(width, field),
        )
        .into()
    }
}
