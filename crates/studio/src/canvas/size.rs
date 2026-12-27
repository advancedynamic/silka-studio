//! Resizing: a component by its handles, and the window around the page.

use std::rc::Rc;

use silka::core::app::app as headless;
use silka::core::input::{DragPhase, Modifiers};
use silka::core::view::with_theme;
use silka::paint::{Point, Size as Points};
use silka::prelude::*;
use silka::widgets::design_surface::{ResizeHandle, SurfaceHandle, SurfaceResize};
use studio_model::document::{Layout, NodeId, Size};
use studio_model::editor::Edit;
use studio_runtime::{LoadedProject, Mode, Session};

use crate::studio::{Device, Studio};

/// How near an edge has to be to a natural size to jump to it, on the screen.
const SNAP: f32 = 6.0;
/// The smallest size a component can be dragged to.
const SMALLEST: f32 = 16.0;

/// A component that is being resized.
pub struct Resizing {
    node: NodeId,
    layout: Layout,
    /// How large it is when it is as large as its content, and when it takes
    /// all the room there is.
    content: Points,
    fill: Points,
}

/// A window size that is none of the devices, for one project and device.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    session: u64,
    device: Device,
    size: (f32, f32),
}

/// Whether the size in the layout of a component decides how large it is.
pub(super) fn is_resizable(kind: &str) -> bool {
    !matches!(kind, "page" | "dialog" | "tab")
}

/// One side while it is dragged to `to`.
fn snapped(to: f32, content: f32, fill: f32, near: f32) -> Size {
    let to = to.max(SMALLEST);
    let (from_content, from_fill) = ((to - content).abs(), (to - fill).abs());
    if from_content <= near && from_content <= from_fill {
        Size::Hug
    } else if from_fill <= near {
        Size::Fill
    } else {
        Size::Fixed(f64::from(to.round()))
    }
}

fn in_words(size: Size) -> String {
    match size {
        Size::Hug => "Content".into(),
        Size::Fill => "Fill".into(),
        Size::Fixed(points) => format!("{}", points.round()),
    }
}

impl Studio {
    /// How large a component would be with other sizes, found out by drawing
    /// the page once more where nobody sees it.
    fn sizes_with(&self, node: &str, tries: &[(Option<Size>, Option<Size>)]) -> Vec<Points> {
        let page = self.page.peek();
        let folder = self.folder.peek().unwrap_or_default();
        let changed: Vec<_> = tries
            .iter()
            .filter_map(|(width, height)| {
                let mut project = self.peek(studio_model::Project::clone)?;
                let own = project.pages.iter_mut().find(|p| p.id == page)?;
                own.root.walk_mut(&mut |n| {
                    if n.id == node {
                        n.layout.width = width.unwrap_or(n.layout.width);
                        n.layout.height = height.unwrap_or(n.layout.height);
                    }
                });
                let folder = folder.clone();
                Some(LoadedProject { project, folder })
            })
            .collect();
        let Some(first) = changed.first().cloned() else {
            return Vec::new();
        };
        let (width, height) = self.peek_canvas_size();
        let theme = self
            .peek(|project| super::look::theme_of(project, Appearance::Light))
            .unwrap_or_else(active_theme);
        let handle = SurfaceHandle::new();
        let shown = handle.clone();
        let mut ui = headless(move |cx| {
            let session: Rc<Session> = cx.expect_env();
            let project = session.project();
            let page = project.project.page(&page).cloned();
            with_theme(theme, || match &page {
                Some(page) => design_surface(studio_runtime::page_view(cx, &session, page))
                    .handle(&shown)
                    .content_constraints(BoxConstraints::new(width, width, height, f32::INFINITY))
                    .into(),
                None => crate::kit::gap(0.0, 0.0),
            })
        })
        .with_env(|rt| Rc::new(Session::new(rt, first, Mode::Design)))
        .sized(width, height);
        let session: Rc<Session> = ui.env().expect("just given");
        session.reveal(Some(node.to_string()));
        let mut found = Vec::new();
        for project in changed {
            session.set_project(project);
            for _ in 0..4 {
                ui.frame();
                if ui.is_idle() {
                    break;
                }
            }
            found.push(handle.rect(node).unwrap_or_default().size);
        }
        found
    }

    fn begin_resize(&self, r: &SurfaceResize) -> Option<Resizing> {
        let node = r.tag.as_str();
        let layout = self.peek_page(|_, page| page.root.find(node).map(|n| n.layout.clone()))??;
        let (across, down) = r.handle.edges();
        let both = |size: Size| ((across != 0).then_some(size), (down != 0).then_some(size));
        let sizes = self.sizes_with(node, &[both(Size::Hug), both(Size::Fill)]);
        let [content, fill] = sizes[..] else {
            return None;
        };
        Some(Resizing {
            node: node.to_string(),
            layout,
            content,
            fill,
        })
    }

    pub(super) fn resize(&self, r: &SurfaceResize) {
        if r.phase == DragPhase::Start {
            self.stop_writing();
            self.finish_typing();
            *self.canvas.resizing.borrow_mut() = self.begin_resize(r);
        }
        let held = self.canvas.resizing.borrow();
        let Some(begun) = held.as_ref().filter(|b| b.node == r.tag.as_str()) else {
            return;
        };
        let mut new = begun.layout.clone();
        if r.phase != DragPhase::Cancel {
            let (across, down) = r.handle.edges();
            let mut to = r.to.size;
            if r.modifiers.contains(Modifiers::SHIFT) && across != 0 && down != 0 {
                let from = r.from.size;
                to.height = to.width * from.height / from.width.max(1.0);
            }
            let free =
                r.modifiers.contains(Modifiers::COMMAND) || r.modifiers.contains(Modifiers::ALT);
            // Less than nothing: no edge is that near.
            let near = if free { -1.0 } else { SNAP / self.zoom.peek() };
            let mut words = Vec::new();
            if across != 0 {
                new.width = snapped(to.width, begun.content.width, begun.fill.width, near);
                words.push(in_words(new.width));
            }
            if down != 0 {
                new.height = snapped(to.height, begun.content.height, begun.fill.height, near);
                words.push(in_words(new.height));
            }
            let note = (r.phase != DragPhase::End).then(|| (begun.node.clone(), words.join(" × ")));
            self.canvas.note.set_if_changed(note);
        }
        self.tell(self.edit_typing(
            "resize",
            "Resize component",
            vec![Edit::SetLayout {
                page: self.page.peek(),
                node: begun.node.clone(),
                layout: new,
            }],
        ));
        drop(held);
        if matches!(r.phase, DragPhase::End | DragPhase::Cancel) {
            self.canvas.note.set_if_changed(None);
            *self.canvas.resizing.borrow_mut() = None;
            self.finish_typing();
        }
    }

    /// Makes a component as large as its content again.
    pub(super) fn fit_to_content(&self, node: &str, handle: ResizeHandle) {
        let (across, down) = handle.edges();
        let width = (across != 0).then_some(Size::Hug);
        self.set_sizes(node, width, (down != 0).then_some(Size::Hug));
    }

    pub(crate) fn set_sizes(&self, node: &str, width: Option<Size>, height: Option<Size>) {
        let found = self.peek_page(|_, page| page.root.find(node).map(|n| n.layout.clone()));
        let Some(mut layout) = found.flatten() else {
            return;
        };
        layout.width = width.unwrap_or(layout.width);
        layout.height = height.unwrap_or(layout.height);
        self.finish_typing();
        self.edit(Edit::SetLayout {
            page: self.page.peek(),
            node: node.to_string(),
            layout,
        });
    }

    // -- the window ---------------------------------------------------------

    /// The size the user gave the window, if it is about what is shown now.
    pub(super) fn own_frame(&self) -> Option<(f32, f32)> {
        let device = self.device.get();
        self.canvas
            .frame
            .get()
            .filter(|f| f.session == self.session.get() && f.device == device)
            .map(|f| f.size)
    }

    /// The size of the window the page is shown in.
    pub(super) fn canvas_size(&self) -> (f32, f32) {
        let device = self.device.get();
        let given = self.read(|project| device.size(project));
        let (width, height) = self.own_frame().or(given).unwrap_or((800.0, 600.0));
        (width.round(), height.round())
    }

    fn peek_canvas_size(&self) -> (f32, f32) {
        silka::core::signals::untracked(|| self.canvas_size())
    }

    /// The edge of the window goes `by` this much on the screen.
    pub(super) fn resize_frame(&self, by: Point) {
        let (width, height) = self.own_frame().unwrap_or_else(|| self.peek_canvas_size());
        let zoom = self.zoom.peek();
        // A page in the middle grows at both sides, one that is wider than the
        // room only at the end. Either way the edge stays under the pointer.
        let room = self.canvas.across.extent();
        let left = ((room - width * zoom - 2.0) * 0.5).max(super::DESK);
        let edge = left + width * zoom + by.x;
        let centred = 2.0 * edge - room + 2.0;
        let shown = if (room - centred - 2.0) * 0.5 > super::DESK {
            centred
        } else {
            edge - super::DESK
        };
        let width = if by.x == 0.0 { width } else { shown / zoom };
        self.fit.set_if_changed(false);
        self.canvas.frame.set(Some(Frame {
            session: self.session.get(),
            device: self.device.peek(),
            size: (
                width.clamp(200.0, 4000.0),
                (height + by.y / zoom).clamp(150.0, 4000.0),
            ),
        }));
    }

    pub(super) fn reset_frame(&self) {
        self.canvas.frame.set(None);
        self.fit.set_if_changed(true);
        // The zoom that fits is worked out after a frame.
        self.focus_on("canvas");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_edge_jumps_to_the_sizes_that_mean_something() {
        assert_eq!(snapped(123.0, 120.0, 500.0, 6.0), Size::Hug);
        assert_eq!(snapped(495.0, 120.0, 500.0, 6.0), Size::Fill);
        assert_eq!(snapped(300.4, 120.0, 500.0, 6.0), Size::Fixed(300.0));
        assert_eq!(snapped(120.0, 120.0, 500.0, -1.0), Size::Fixed(120.0));
        assert_eq!(snapped(2.0, 120.0, 500.0, 6.0), Size::Fixed(16.0));
        // As large as the content is what it was before anybody said more.
        assert_eq!(snapped(500.0, 500.0, 500.0, 6.0), Size::Hug);
    }
}
