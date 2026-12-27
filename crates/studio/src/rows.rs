//! A list of rows that can be selected, renamed, and put in another order by
//! dragging: the layers and the pages.
//!
//! The rows lie on a design surface, the same one the canvas uses, because it
//! can tell a click with Shift, a double click and the start of a drag apart.

use std::rc::Rc;

use silka::core::access::AccessRole;
use silka::core::input::{KeyEvent, Modifiers};
use silka::core::tree::ViewTag;
use silka::core::view::{pad, tagged};
use silka::paint::Point;
use silka::prelude::*;
use silka::widgets::design_surface::SurfacePointer;
use silka::widgets::Icon;

use crate::area::{area, filled};
use crate::kit::*;
use crate::studio::{Carried, Studio};

/// The room one level of nesting takes.
const STEP: f32 = 14.0;
/// The arrow that opens and closes a branch.
const ARROW: f32 = 16.0;

pub struct RowSpec {
    pub id: String,
    pub depth: usize,
    /// `Some` for a row that has others under it: whether they are shown.
    pub open: Option<bool>,
    pub picture: Icon,
    pub title: String,
    /// Smaller, after the title.
    pub detail: String,
    /// Pictures at the end of the row, with what they mean.
    pub marks: Vec<(Icon, &'static str)>,
    pub selected: bool,
    pub faded: bool,
}

/// Where something that is being dragged would land.
#[derive(Debug, Clone, PartialEq)]
pub enum Landing {
    /// Between two rows: before the one with this number, this deep.
    Before { row: usize, depth: usize },
    /// Inside this row.
    Into(usize),
}

/// A row and how far down it the pointer is, from 0 to 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Over {
    pub row: usize,
    pub part: f32,
}

type OnRow<T> = Rc<dyn Fn(&str, T)>;

type Carry = Rc<dyn Fn(&str) -> Option<DragItem>>;
type Aim = Rc<dyn Fn(&Carried, Over) -> Option<Landing>>;
type OnDrop = Rc<dyn Fn(&Carried, Over)>;

pub struct RowList {
    pub tag: &'static str,
    pub label: &'static str,
    pub rows: Vec<RowSpec>,
    /// A press on a row; twice is a double click.
    pub on_press: OnRow<Modifiers>,
    pub on_open: OnRow<()>,
    pub on_toggle: OnRow<()>,
    pub on_menu: OnRow<Point>,
    pub on_hover: Rc<dyn Fn(Option<String>)>,
    pub on_key: Rc<dyn Fn(&KeyEvent) -> bool>,
    pub carry: Carry,
    pub aim: Aim,
    pub on_drop: OnDrop,
}

/// Must be called from a component of its own: it keeps state.
pub fn row_list(studio: &Studio, list: RowList) -> View {
    let t = active_theme();
    let hovered = use_signal(|| None::<String>);
    let landing = use_signal(|| None::<Landing>);
    let renaming = studio.renaming.get();
    let is_renaming = renaming
        .as_ref()
        .is_some_and(|(id, _)| list.rows.iter().any(|r| r.id == *id));

    let count = list.rows.len();
    let depths: Rc<Vec<(usize, bool)>> = Rc::new(
        list.rows
            .iter()
            .map(|r| (r.depth, r.open.is_some()))
            .collect(),
    );
    let ids: Rc<Vec<String>> = Rc::new(list.rows.iter().map(|r| r.id.clone()).collect());

    // The rows are the content of a surface, which a screen reader cannot look
    // into. The list has the keyboard, so its name says where the arrows are.
    let chosen: Vec<_> = list
        .rows
        .iter()
        .filter(|r| r.selected)
        .map(|r| format!("{} {}", r.title, r.detail).trim().to_string())
        .collect();
    let label = match chosen.as_slice() {
        [] => list.label.to_string(),
        [one] => format!("{}: {one}", list.label),
        many => format!("{}: {} selected", list.label, many.len()),
    };

    let over = hovered.get();
    let aimed = landing.get();
    let views = list.rows.into_iter().enumerate().map(|(i, r)| {
        let naming = renaming.as_ref().filter(|(id, _)| *id == r.id);
        let into = aimed == Some(Landing::Into(i));
        let is_over = over.as_deref() == Some(r.id.as_str());
        let id = r.id.clone();
        tagged(
            &id,
            row_view(
                studio,
                &t,
                r,
                naming.map(|(_, text)| text.as_str()),
                is_over,
                into,
            ),
        )
    });
    let rows = filled(stretched(views.collect::<Vec<_>>()));
    let line_at = match aimed {
        Some(Landing::Before { row, depth }) => Some((row, depth)),
        _ => None,
    };
    // Always there, so that the rows keep their place in the tree.
    let (row, depth) = line_at.unwrap_or_default();
    let color = if line_at.is_some() {
        t.color.accent
    } else {
        invisible()
    };
    let mark = pad(
        edges(
            (row as f32 * ROW - 1.0).max(0.0),
            8.0,
            0.0,
            10.0 + depth as f32 * STEP,
        ),
        high(2.0, divider().thickness_raw(2.0).color_raw(color)),
    );
    let content = stack([rows, mark.into()]).alignment(silka::core::tree::Alignment::TOP_START);

    let hit = |p: &SurfacePointer| p.innermost().map(|tag| tag.as_str().to_string());
    let RowList {
        on_press,
        on_open,
        on_toggle,
        on_menu,
        on_hover,
        on_key,
        carry,
        aim,
        on_drop,
        ..
    } = list;
    let (arrows, names) = (depths.clone(), ids.clone());
    let surface = design_surface(content)
        .label(label)
        .active(!is_renaming)
        .on_pointer(move |p| match p.phase {
            SurfacePhase::Down => {
                let Some(id) = hit(p) else { return };
                let at = names.iter().position(|n| *n == id);
                let (depth, branch) = at.map_or((0, false), |i| arrows[i]);
                let from = 6.0 + depth as f32 * STEP;
                if branch && (from..from + ARROW).contains(&p.content.x) {
                    on_toggle(&id, ());
                } else {
                    on_press(&id, p.modifiers);
                }
            }
            SurfacePhase::DoubleClick => {
                if let Some(id) = hit(p) {
                    on_open(&id, ());
                }
            }
            SurfacePhase::ContextMenu => {
                if let Some(id) = hit(p) {
                    on_menu(&id, p.window);
                }
            }
            SurfacePhase::Move => {
                let id = hit(p);
                if hovered.peek_with(|h| *h != id) {
                    hovered.set(id.clone());
                    on_hover(id);
                }
            }
            SurfacePhase::Leave => {
                hovered.set_if_changed(None);
                on_hover(None);
            }
            _ => {}
        })
        .on_key(move |k| on_key(k))
        .drag_from(&studio.drag, move |p| carry(p.innermost()?.as_str()));

    let over_row = move |at: Point| {
        let y = (at.y / ROW).max(0.0);
        let row = (y as usize).min(count.saturating_sub(1));
        Over {
            row,
            part: (y - row as f32).clamp(0.0, 1.0),
        }
    };
    let target = drop_target::<Carried>(surface).on_drag(move |d| match d.phase {
        DropPhase::Enter | DropPhase::Move if count > 0 => {
            landing.set_if_changed(aim(&d.payload, over_row(d.local)));
        }
        DropPhase::Drop if count > 0 => {
            landing.set(None);
            on_drop(&d.payload, over_row(d.local));
        }
        _ => landing.set(None),
    });
    tagged(list.tag, target)
}

fn row_view(
    studio: &Studio,
    t: &Theme,
    r: RowSpec,
    naming: Option<&str>,
    hovered: bool,
    into: bool,
) -> View {
    let ink = if r.faded { pale_ink(t) } else { t.color.label };
    let arrow: View = match r.open {
        Some(open) => center(
            small_icon(if open {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            })
            .size_raw(10.0)
            .color_raw(soft_ink(&active_theme())),
        )
        .into(),
        None => gap(0.0, 0.0),
    };
    let title: View = match naming {
        Some(text) => {
            let (typing, done) = (studio.clone(), studio.clone());
            let field = input(text, "Name")
                .key("rename")
                .min_height(ROW - 2.0)
                .on_change(move |text| {
                    let text = text.to_string();
                    typing.renaming.update(|r| {
                        if let Some(r) = r {
                            r.1 = text;
                        }
                    });
                })
                .on_submit(move |_| done.finish_rename());
            tagged(ViewTag::new("rename"), field)
        }
        None => row([
            View::from(body(&r.title).text_color_raw(ink)),
            expanded(
                faint(&r.detail)
                    .size(11.0)
                    .text_color_raw(pale_ink(&active_theme())),
            )
            .into(),
        ])
        .spacing(6.0)
        .cross(CrossAlign::Center)
        .into(),
    };
    let marks = r.marks.into_iter().map(|(icon, name)| {
        icon.size_raw(14.0)
            .color_raw(soft_ink(&active_theme()))
            .label(name)
            .into()
    });
    let picture = r
        .picture
        .color_raw(if r.faded { pale_ink(t) } else { soft_ink(t) });
    let inside = row([
        sized(ARROW, ROW, arrow),
        sized(20.0, ROW, align_start(picture)),
        expanded(title).into(),
    ]
    .into_iter()
    .chain(marks))
    .spacing(0.0)
    .cross(CrossAlign::Center)
    .padding(edges(0.0, 8.0, 0.0, 2.0 + r.depth as f32 * STEP));
    let fill = match (into, r.selected, hovered) {
        (true, _, _) | (_, true, _) => chosen_color(t),
        (_, _, true) => t.color.surface_hover,
        _ => invisible(),
    };
    let mut shown = area(&r.title, high(ROW, inside))
        .role(AccessRole::TreeItem)
        .focusable(false)
        .radius(5.0)
        .selected(r.selected)
        .colors(fill, fill, fill);
    if let Some(open) = r.open {
        shown = shown.expanded(open);
    }
    if into {
        shown = shown.border(t.color.accent);
    }
    pad(edges(0.0, 4.0, 0.0, 4.0), shown).into()
}
