//! The page in the middle of the window, where components are dropped,
//! selected and moved.
//!
//! The page is drawn by the runtime, in a [`Session`] that calls nothing and
//! runs no actions, and in the theme of the project. What is selected or
//! pointed at is drawn above it, so that neither builds the page again.
//!
//! - `look`: the session and the theme
//! - `place`: where something that is dragged goes
//! - `point`: the pointer and the keys
//! - `size`: resizing components and the window around the page
//! - `write`: typing a text where it stands

mod look;
mod place;
mod point;
mod size;
mod write;

use std::cell::{Cell, RefCell};

use silka::core::access::AccessRole;
use silka::core::app::component_with;
use silka::core::signals::{Runtime, Signal};
use silka::core::tree::ViewTag;
use silka::core::view::{align, pad, tagged, with_theme};
use silka::paint::{Insets, Point, Rect};
use silka::prelude::*;
use silka::widgets::design_surface::SurfaceMarks;
use silka::widgets::ScrollHandle;
use studio_model::document::NodeId;
use studio_runtime::Session;

use crate::area::{area, grip, zoom_area};
use crate::kit::*;
use crate::studio::{Carried, Studio};

pub(crate) use look::theme_of;
pub(crate) use place::columns_of;
pub use place::DataItem;

/// What the canvas remembers between frames, reached as `studio.canvas`.
pub struct CanvasState {
    /// The page as it is drawn, with the number of the project it is for.
    session: RefCell<Option<(u64, Session)>>,
    /// The text that is being typed on the page.
    writing: Signal<Option<write::Writing>>,
    /// The rubber band.
    band: Signal<Option<Rect>>,
    band_start: RefCell<Option<point::Band>>,
    /// The size of the component that is being resized, in words.
    note: Signal<Option<(NodeId, String)>>,
    resizing: RefCell<Option<size::Resizing>>,
    /// A window size of one's own.
    frame: Signal<Option<size::Frame>>,
    /// Light or dark, for a project that follows the computer.
    appearance: Signal<Option<Appearance>>,
    /// The tab or dialog that is opened on the canvas.
    opened: RefCell<Option<NodeId>>,
    /// Alt or Command is held while something is dragged here.
    as_text: Cell<bool>,
    across: ScrollHandle,
    down: ScrollHandle,
}

impl CanvasState {
    pub fn new(rt: &Runtime) -> Self {
        Self {
            session: RefCell::default(),
            writing: rt.signal(None),
            band: rt.signal(None),
            band_start: RefCell::default(),
            note: rt.signal(None),
            resizing: RefCell::default(),
            frame: rt.signal(None),
            appearance: rt.signal(None),
            opened: RefCell::default(),
            as_text: Cell::new(false),
            across: ScrollHandle::new(),
            down: ScrollHandle::new(),
        }
    }
}

/// The room around the page.
const DESK: f32 = 28.0;
/// Room beside the page that is always there, for the border.
const AROUND: f32 = 2.0 * DESK + 4.0;
/// How thick the edges of the window frame are that can be dragged.
const GRIP: f32 = 10.0;

/// Smaller than this nothing on the page can be read, and scrolling is better.
const SMALLEST_FIT: f32 = 0.5;

/// The zoom at which a page of this width fits in the room there is. Never
/// larger than real, because that looks like a mistake.
pub(crate) fn fitting_zoom(room: f32, page: f32) -> f32 {
    let zoom = (room - AROUND) / page.max(1.0);
    ((zoom * 100.0).floor() / 100.0).clamp(SMALLEST_FIT, 1.0)
}

pub fn canvas(cx: &BuildCtx) -> View {
    let studio: Studio = cx.expect_env();
    let t = active_theme();
    let zoom = studio.zoom.get();
    let (Some(session), Some((page, is_empty))) = (
        studio.shown_session(),
        studio.read_page(|_, page| (page.id.clone(), page.root.children.is_empty())),
    ) else {
        return gap(0.0, 0.0);
    };
    let (width, height) = studio.canvas_size();
    let theme = studio.project_theme();
    let shown = (studio.session.get(), page.clone());
    let content = with_theme(theme, || {
        component_with("page", shown, move |cx| {
            let project = session.project();
            match project.project.page(&page) {
                Some(page) => studio_runtime::page_view(cx, &session, page),
                None => gap(0.0, 0.0),
            }
        })
    });

    let s = || studio.clone();
    let (marks, name, pointer, key, resize, fit, carry) = (s(), s(), s(), s(), s(), s(), s());
    let surface = design_surface(content)
        .label(if is_empty { "Page, empty" } else { "Page" })
        .handle(&studio.surface)
        .zoom(zoom)
        .content_constraints(BoxConstraints::new(width, width, height, f32::INFINITY))
        .marks(move || marks.marks())
        .describe(move |tag| name.title_of(tag))
        .on_pointer(move |p| pointer.canvas_pointer(p))
        .on_key(move |k| key.canvas_key(k))
        .on_resize(move |r| resize.resize(r))
        .on_fit(move |tag, handle| fit.fit_to_content(tag.as_str(), handle))
        .drag_from(&studio.drag, move |p| carry.carry_node(&carry.pointed(p)?));
    let (drop, data) = (s(), s());
    let surface = drop_target::<Carried>(surface).on_drag(move |d| {
        drop.dragged(&*d.payload, d.phase, d.local);
    });
    let surface = drop_target::<DataItem>(surface).on_drag(move |d| {
        use silka::core::input::Modifiers;
        data.canvas
            .as_text
            .set(d.modifiers.contains(Modifiers::ALT));
        data.dragged(&*d.payload, d.phase, d.local);
    });

    let (opener, writer) = (s(), s());
    let paper = stack([
        tagged("canvas", surface),
        component("open", move |_| {
            opener.show_selected();
            gap(0.0, 0.0)
        }),
        component("write", move |_| writer.writer()),
    ])
    .alignment(silka::core::tree::Alignment::TOP_START)
    .background(theme.color.background)
    .border(1.0, line_color(&t))
    .shadow(t.shadow.sm);
    let paper = wide(width * zoom + 2.0, pad(Insets::all(1.0), paper));

    let framed = |across: bool, down: bool, label: &str| {
        let studio = studio.clone();
        grip(label, across, down, move |by| {
            studio.resize_frame(Point::new(
                if across { by.x } else { 0.0 },
                if down { by.y } else { 0.0 },
            ));
        })
    };
    let desk = pad(
        edges(DESK - 16.0, DESK - GRIP, DESK - GRIP, DESK),
        column([
            component("caption", {
                let studio = s();
                move |_| studio.caption()
            }),
            row([paper, wide(GRIP, framed(true, false, "Window width"))])
                .cross(CrossAlign::Stretch)
                .into(),
            row([
                sized(
                    width * zoom + 2.0,
                    GRIP,
                    framed(false, true, "Window height"),
                ),
                sized(GRIP, GRIP, framed(true, true, "Window size")),
            ])
            .into(),
        ])
        .cross(CrossAlign::Start),
    );
    let zooming = s();
    let desk = zoom_area(
        align(desk).top_center().shrink_wrap(),
        move |factor, window| zooming.zoom_at(factor, window),
    );
    let desk = scroll_view(
        scroll_view(desk)
            .horizontal()
            .handle(&studio.canvas.across)
            .fill_viewport()
            .focusable(false),
    )
    .handle(&studio.canvas.down)
    .fill_viewport()
    .focusable(false);
    let deselect = s();
    let desk = area("", stack([View::from(desk)]).expand().clip())
        .role(AccessRole::Container)
        .focusable(false)
        .colors(desk_color(&t), desk_color(&t), desk_color(&t))
        .radius(0.0)
        .on_down()
        .on_press(move |_| {
            deselect.stop_writing();
            deselect.select(Vec::new());
            deselect.focus_on("canvas");
        });
    tagged("desk", desk)
}

impl Studio {
    /// What is drawn above the page.
    fn marks(&self) -> SurfaceMarks {
        let selection = self.selection.get();
        let target = self.target.get();
        let note = self.canvas.note.get();
        // The handles would stick out behind the field.
        let typing = self.canvas.writing.with(Option::is_some);
        let theme = self.project_theme();
        let chosen = self
            .read_page(|_, page| {
                let one = selection.len() == 1;
                let marked = |id: &NodeId| {
                    let node = page.root.find(id)?;
                    let is_page = node.id == page.root.id;
                    let mut mark = selected(id)
                        .name(if is_page {
                            page.name.clone()
                        } else {
                            crate::studio::node_title(node)
                        })
                        .resizable(one && !is_page && !typing && size::is_resizable(&node.kind));
                    if one && look::holds_children(node) {
                        mark = mark.spacing(look::padding(&theme, node));
                    }
                    if let Some((_, words)) = note.as_ref().filter(|(of, _)| of == id) {
                        mark = mark.note(words);
                    }
                    Some(mark)
                };
                selection.iter().filter_map(marked).collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let dialog = self.open_dialog();
        let hidden = self
            .read_page(|_, page| {
                // Behind a dialog everything is pale already.
                let front = dialog.and_then(|id| page.root.find(&id));
                look::only_sometimes(front.unwrap_or(&page.root))
            })
            .unwrap_or_default();
        let wash = theme.color.background;
        SurfaceMarks::new()
            .faded(hidden, wash.with_alpha(0.6))
            .selection(chosen)
            .hovered(self.hovered.get().map(ViewTag::from))
            .highlighted(target.as_ref().map(|at| at.parent.clone()))
            .insertion(target)
            .band(self.canvas.band.get())
    }

    /// The zoom goes up or down while what is at `window` stays there.
    fn zoom_at(&self, factor: f32, window: Point) {
        use crate::studio::{MAX_ZOOM, MIN_ZOOM};
        let old = self.zoom.peek();
        let new = (old * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        if new == old {
            return;
        }
        let at = self.surface.to_surface(window);
        let (across, down) = (&self.canvas.across, &self.canvas.down);
        let width = self.canvas_size().0;
        // The page is in the middle as long as there is room beside it.
        let left = |zoom: f32| ((across.extent() - width * zoom - 2.0) * 0.5).max(DESK);
        let grows = new / old - 1.0;
        across.jump_to(across.offset() + at.x * grows + left(new) - left(old));
        down.jump_to(down.offset() + at.y * grows);
        self.set_zoom(new);
    }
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
