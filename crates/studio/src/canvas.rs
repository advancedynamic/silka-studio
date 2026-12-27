//! The page in the middle of the window, where components are dropped,
//! selected and moved.
//!
//! [`page_view`] is the only part that knows how a component looks. For now it
//! draws the boxes of [`crate::sketch`].

use silka::core::access::AccessRole;
use silka::core::input::{DragPhase, KeyCode, KeyEvent, NamedKey};
use silka::core::signals::Runtime;
use silka::core::tree::ViewTag;
use silka::core::view::{constrained, pad, tagged};
use silka::paint::{Insets, Point};
use silka::prelude::*;
use silka::widgets::design_surface::{Insertion, SurfaceResize};
use studio_model::catalog;
use studio_model::document::{Node, Size};
use studio_model::editor::Edit;

use crate::kit::*;
use crate::sketch::page_sketch;
use crate::studio::{node_title, Carried, Studio};

/// What the canvas remembers between frames, reached as `studio.canvas`. Nothing yet:
/// signals and caches of this module go here, not in [`crate::studio`].
pub struct CanvasState {}

impl CanvasState {
    pub fn new(_rt: &Runtime) -> Self {
        Self {}
    }
}

/// The room around the page.
const DESK: f32 = 28.0;
/// Room beside the page that is always there, for the border.
const AROUND: f32 = 2.0 * DESK + 4.0;

/// Smaller than this nothing on the page can be read, and scrolling is better.
const SMALLEST_FIT: f32 = 0.5;

/// The zoom at which a page of this width fits in the room there is. Never
/// larger than real, because that looks like a mistake.
pub(crate) fn fitting_zoom(room: f32, page: f32) -> f32 {
    let zoom = (room - AROUND) / page.max(1.0);
    ((zoom * 100.0).floor() / 100.0).clamp(SMALLEST_FIT, 1.0)
}

/// What to do with a page that has nothing on it.
fn empty_page(t: &Theme, height: f32) -> View {
    pad(
        edges((height * 0.36).max(40.0), 24.0, 24.0, 24.0),
        column([
            text("This page is empty")
                .size(20.0)
                .font_semibold()
                .text_color_raw(soft_ink(t))
                .into(),
            View::from(
                text("Drag something here from the components at the left, or double-click it.")
                    .size(15.0)
                    .text_color_raw(soft_ink(t)),
            ),
        ])
        .spacing(6.0)
        .cross(CrossAlign::Center),
    )
    .into()
}

/// How the open page looks on the canvas. **This is the one function the
/// runtime takes over**: every component needs the tag of its id, and a
/// container lays its children out in its own direction. As long as that stays
/// so, selecting, dragging, resizing and scrolling keep working.
///
/// It is called while the canvas is built, so what it reads is followed.
pub fn page_view(_cx: &BuildCtx, studio: &Studio) -> Option<View> {
    studio.read_page(|_, page| page_sketch(page))
}

impl Studio {
    /// Where something dragged to `at` on the canvas would go.
    fn aim(&self, what: &Carried, at: Point) -> Option<Insertion> {
        let moving = match what {
            Carried::Nodes(nodes) => nodes.first().map(ViewTag::from),
            _ => None,
        };
        let place = self.surface.place(at, moving.as_ref(), |tag| {
            self.peek_page(|_, page| {
                let Some(parent) = page.root.find(tag.as_str()) else {
                    return false;
                };
                match what {
                    Carried::New(kind) => Self::takes(parent, kind),
                    Carried::Nodes(nodes) => {
                        let path = page.root.path_to(&parent.id);
                        nodes.iter().all(|id| {
                            let Some(node) = page.root.find(id) else {
                                return false;
                            };
                            let own = parent.children.iter().any(|c| c.id == *id);
                            !path.iter().any(|p| p.id == *id)
                                && if own {
                                    catalog::fits(&parent.kind, &node.kind).is_ok()
                                } else {
                                    Self::takes(parent, &node.kind)
                                }
                        })
                    }
                    Carried::Page(_) => false,
                }
            })
            .unwrap_or(false)
        })?;
        Some(place)
    }

    fn resize(&self, r: &SurfaceResize) {
        let Some(layout) = self
            .peek_page(|_, page| page.root.find(r.tag.as_str()).map(|n| n.layout.clone()))
            .flatten()
        else {
            return;
        };
        let (across, down) = r.handle.edges();
        let mut new = layout;
        let to = if r.phase == DragPhase::Cancel {
            r.from
        } else {
            r.to
        };
        if across != 0 {
            new.width = Size::Fixed(f64::from(to.size.width.max(16.0).round()));
        }
        if down != 0 {
            new.height = Size::Fixed(f64::from(to.size.height.max(16.0).round()));
        }
        let page = self.page.peek();
        drop(self.edit_typing(
            "resize",
            "Resize component",
            vec![Edit::SetLayout {
                page,
                node: r.tag.as_str().to_string(),
                layout: new,
            }],
        ));
        if r.phase == DragPhase::End {
            self.finish_typing();
        }
    }

    fn canvas_key(&self, key: &KeyEvent) -> bool {
        if !key.modifiers.is_empty() {
            return self.run_key(key, true);
        }
        let KeyCode::Named(named) = &key.code else {
            return self.run_key(key, true);
        };
        let main = self.selection.peek_with(|s| s.last().cloned());
        let next = self.peek_page(|_, page| {
            let Some(id) = main else {
                return Some(page.root.id.clone());
            };
            let of = |n: &Node| Some(n.id.clone());
            let beside = |by: isize| {
                let (parent, at) = page.root.parent_of(&id)?;
                parent.children.get(at.checked_add_signed(by)?).and_then(of)
            };
            match named {
                NamedKey::ArrowDown | NamedKey::ArrowRight => {
                    beside(1).or_else(|| page.root.find(&id)?.children.first().and_then(of))
                }
                NamedKey::ArrowUp | NamedKey::ArrowLeft => {
                    beside(-1).or_else(|| of(page.root.parent_of(&id)?.0))
                }
                NamedKey::Enter => page.root.find(&id)?.children.first().and_then(of),
                NamedKey::Escape => of(page.root.parent_of(&id)?.0),
                _ => None,
            }
        });
        match named {
            NamedKey::ArrowDown
            | NamedKey::ArrowRight
            | NamedKey::ArrowUp
            | NamedKey::ArrowLeft
            | NamedKey::Enter
            | NamedKey::Escape => {
                match next.flatten() {
                    Some(next) => self.select(vec![next]),
                    None if named == &NamedKey::Escape => self.select(Vec::new()),
                    None => {}
                }
                true
            }
            _ => self.run_key(key, true),
        }
    }
}

pub fn canvas(cx: &BuildCtx) -> View {
    let studio: Studio = cx.expect_env();
    let t = active_theme();
    let zoom = studio.zoom.get();
    let device = studio.device.get();
    let about = studio.read_page(|project, page| {
        let size = device.size(project);
        let caption = format!("{}  {} × {}", page.name, size.0, size.1);
        (size, caption, page.root.children.is_empty())
    });
    let (Some(view), Some(((width, height), caption, is_empty))) = (page_view(cx, &studio), about)
    else {
        return gap(0.0, 0.0);
    };
    let view = if is_empty {
        // Part of the content, so that it takes no clicks away.
        let whole = BoxConstraints::new(width, width, height, f32::INFINITY);
        stack([constrained(whole, view).into(), empty_page(&t, height)])
            .alignment(silka::core::tree::Alignment::TOP_CENTER)
            .into()
    } else {
        view
    };
    let selection = studio.selection.get();
    let chosen = studio
        .peek_page(|_, page| {
            selection
                .iter()
                .filter_map(|id| {
                    let node = page.root.find(id)?;
                    let is_page = node.id == page.root.id;
                    Some(
                        selected(id)
                            .name(if is_page {
                                page.name.clone()
                            } else {
                                node_title(node)
                            })
                            .resizable(!is_page && selection.len() == 1),
                    )
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let target = studio.target.get();

    let s = || studio.clone();
    let (pointer, key, resize, carry) = (s(), s(), s(), s());
    let surface = design_surface(view)
        .label(if is_empty { "Page, empty" } else { "Page" })
        .handle(&studio.surface)
        .zoom(zoom)
        .content_constraints(BoxConstraints::new(width, width, height, f32::INFINITY))
        .selection(chosen)
        .hovered(studio.hovered.get().map(ViewTag::from))
        .highlighted(target.as_ref().map(|at| at.parent.clone()))
        .insertion(target)
        .on_pointer(move |p| {
            use silka::core::input::Modifiers;
            let id = p.innermost().map(|tag| tag.as_str().to_string());
            match p.phase {
                SurfacePhase::Down => match id {
                    Some(id)
                        if p.modifiers.contains(Modifiers::SHIFT)
                            || p.modifiers.contains(Modifiers::COMMAND) =>
                    {
                        pointer.toggle_selected(&id);
                    }
                    // A press on one of several keeps them, so they can be
                    // dragged together.
                    Some(id)
                        if pointer
                            .selection
                            .peek_with(|s| s.len() > 1 && s.contains(&id)) => {}
                    id => pointer.select(id.into_iter().collect()),
                },
                SurfacePhase::Up => {
                    if let Some(id) = id.filter(|_| p.modifiers.is_empty()) {
                        if pointer.selection.peek_with(|s| s.len() > 1) {
                            pointer.select(vec![id]);
                        }
                    }
                }
                SurfacePhase::DoubleClick => pointer.focus_on("first field"),
                SurfacePhase::ContextMenu => {
                    if let Some(id) = id {
                        pointer.component_menu_at(&id, p.window);
                    }
                }
                SurfacePhase::Move => {
                    pointer.hovered.set_if_changed(id);
                }
                SurfacePhase::Leave => {
                    pointer.hovered.set_if_changed(None);
                }
                SurfacePhase::Cancel => {}
            }
        })
        .on_key(move |k| key.canvas_key(k))
        .on_resize(move |r| resize.resize(r))
        .drag_from(&studio.drag, move |p| {
            carry.carry_node(p.innermost()?.as_str())
        });

    let drop = studio.clone();
    let surface = drop_target::<Carried>(surface).on_drag(move |d| match d.phase {
        DropPhase::Enter | DropPhase::Move => {
            drop.target.set_if_changed(drop.aim(&d.payload, d.local));
        }
        DropPhase::Leave => drop.target.set(None),
        DropPhase::Drop => {
            drop.target.set(None);
            if let Some(at) = drop.aim(&d.payload, d.local) {
                drop.drop_at(&d.payload, at.parent.as_str().to_string(), at.index);
            }
            drop.focus_on("canvas");
        }
    });
    let paper = stack([tagged("canvas", surface)])
        .background(t.color.background)
        .border(1.0, line_color(&t))
        .shadow(t.shadow.sm);
    let desk = pad(
        edges(DESK - 16.0, DESK, DESK, DESK),
        column([
            View::from(small(caption).role(AccessRole::Label)),
            wide(width * zoom + 2.0, pad(Insets::all(1.0), paper)),
        ])
        .spacing(5.0)
        .cross(CrossAlign::Start),
    );
    let desk = silka::core::view::align(desk).top_center().shrink_wrap();
    let desk = stack([View::from(
        scroll_view(scroll_view(desk).horizontal().focusable(false)).focusable(false),
    )])
    .expand()
    .clip()
    .background(desk_color(&t));
    tagged("desk", desk)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_is_made_smaller_to_fit_but_never_larger() {
        assert_eq!(fitting_zoom(2000.0, 1100.0), 1.0);
        assert_eq!(fitting_zoom(910.0, 1100.0), 0.77);
        assert_eq!(fitting_zoom(100.0, 1100.0), SMALLEST_FIT);
    }
}
