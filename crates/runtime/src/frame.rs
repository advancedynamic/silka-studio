//! The two layout nodes the runtime adds to silka: the box around every
//! component with the size the project asks for, and a grid that drops columns
//! when the window gets narrow.

use silka::core::access::{AccessNode, AccessRole};
use silka::core::scheduler::Dirty;
use silka::core::tree::{BoxConstraints, LayoutCtx, RenderNode, TextDirection};
use silka::core::view::{Builder, View, ViewNode};
use silka::paint::{Point, Size};
use studio_model::{Align, Size as Wanted};

/// The size of one component.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Shape {
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub max_width: Option<f32>,
    pub min: Size,
    /// The height for something that has none of its own, such as a table, in
    /// a page that is as tall as its content.
    pub open_height: Option<f32>,
    /// Where it goes when it is narrower than its room.
    pub align: Align,
}

impl Shape {
    pub fn new(width: Wanted, height: Wanted) -> Self {
        let fixed = |size: Wanted| match size {
            Wanted::Fixed(points) => Some(points.max(0.0) as f32),
            _ => None,
        };
        Self {
            width: fixed(width),
            height: fixed(height),
            max_width: None,
            min: Size::ZERO,
            open_height: None,
            align: Align::Start,
        }
    }

    /// The constraints for the content and for the box itself.
    fn constraints(&self, given: BoxConstraints) -> (BoxConstraints, BoxConstraints) {
        let mut own = given.tighten(self.width, self.height);
        if !own.has_bounded_height() {
            if let Some(height) = self.open_height {
                own = own.tighten(None, Some(height.max(own.min_height)));
            }
        }
        own.min_width = own.min_width.max(self.min.width.min(own.max_width));
        own.min_height = own.min_height.max(self.min.height.min(own.max_height));
        let mut inner = own;
        if let Some(widest) = self.max_width.filter(|widest| *widest < own.max_width) {
            inner.max_width = widest;
            inner.min_width = inner.min_width.min(widest);
        }
        (own, inner)
    }
}

/// Puts a component into a box of a certain size. Watchers are components that
/// draw nothing and only follow a condition.
pub(crate) fn framed(shape: Shape, child: View, watchers: Vec<View>) -> View {
    Builder::new(FrameProps { shape })
        .child(child)
        .children(watchers)
        .into()
}

struct FrameProps {
    shape: Shape,
}

struct FrameBox {
    shape: Shape,
}

impl ViewNode for FrameProps {
    fn build(&self) -> Box<dyn RenderNode> {
        Box::new(FrameBox { shape: self.shape })
    }

    fn update(&self, node: &mut dyn RenderNode) -> Dirty {
        match node.downcast_mut::<FrameBox>() {
            Some(node) if node.shape != self.shape => {
                node.shape = self.shape;
                Dirty::LAYOUT | Dirty::PAINT
            }
            _ => Dirty::NONE,
        }
    }
}

impl RenderNode for FrameBox {
    fn layout(&mut self, ctx: &mut LayoutCtx<'_>, constraints: BoxConstraints) -> Size {
        let (own, inner) = self.shape.constraints(constraints);
        let child = ctx.child(0);
        let size = ctx.layout_child(child, inner);
        for index in 1..ctx.child_count() {
            let watcher = ctx.child(index);
            ctx.layout_child(watcher, BoxConstraints::tight(Size::ZERO));
            ctx.place_child(watcher, Point::ZERO);
        }
        let outer = own.constrain(size);
        let free = (outer.width - size.width).max(0.0);
        let at_end = ctx.direction() == TextDirection::Rtl;
        let x = match self.shape.align {
            Align::Center => free / 2.0,
            Align::End if !at_end => free,
            Align::Start | Align::Stretch if at_end => free,
            _ => 0.0,
        };
        ctx.place_child(child, Point::new(x, 0.0));
        outer
    }

    fn access(&self, node: &mut AccessNode) {
        node.role = AccessRole::Container;
    }
}

/// Something with exactly the size of `under` above it.
pub(crate) fn covered(under: View, above: View) -> View {
    Builder::new(CoverProps).child(under).child(above).into()
}

struct CoverProps;

struct CoverBox;

impl ViewNode for CoverProps {
    fn build(&self) -> Box<dyn RenderNode> {
        Box::new(CoverBox)
    }

    fn update(&self, _: &mut dyn RenderNode) -> Dirty {
        Dirty::NONE
    }
}

impl RenderNode for CoverBox {
    fn layout(&mut self, ctx: &mut LayoutCtx<'_>, constraints: BoxConstraints) -> Size {
        let (under, above) = (ctx.child(0), ctx.child(1));
        let size = ctx.layout_child(under, constraints);
        ctx.layout_child(above, BoxConstraints::tight(size));
        ctx.place_child(under, Point::ZERO);
        ctx.place_child(above, Point::ZERO);
        size
    }

    fn access(&self, node: &mut AccessNode) {
        node.role = AccessRole::Container;
    }
}

/// How a component fills its cell in the grid.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Cell {
    pub fills_width: bool,
    pub fills_height: bool,
    pub align: Align,
}

/// Components in columns of the same width, and never narrower than `narrowest`.
pub(crate) fn columns(
    count: usize,
    narrowest: f32,
    gap: f32,
    cells: Vec<Cell>,
    children: Vec<View>,
) -> View {
    Builder::new(ColumnsProps(ColumnsBox {
        count: count.max(1),
        narrowest,
        gap,
        cells,
    }))
    .children(children)
    .into()
}

struct ColumnsProps(ColumnsBox);

#[derive(Clone, PartialEq)]
struct ColumnsBox {
    count: usize,
    narrowest: f32,
    gap: f32,
    cells: Vec<Cell>,
}

impl ViewNode for ColumnsProps {
    fn build(&self) -> Box<dyn RenderNode> {
        Box::new(self.0.clone())
    }

    fn update(&self, node: &mut dyn RenderNode) -> Dirty {
        match node.downcast_mut::<ColumnsBox>() {
            Some(node) if *node != self.0 => {
                node.clone_from(&self.0);
                Dirty::LAYOUT | Dirty::PAINT
            }
            _ => Dirty::NONE,
        }
    }
}

impl ColumnsBox {
    /// The columns that fit, and their width.
    fn fit(&self, width: f32) -> (usize, f32) {
        let fitting = if self.narrowest > 0.0 {
            ((width + self.gap + 0.5) / (self.narrowest + self.gap)).floor() as usize
        } else {
            self.count
        };
        let count = fitting.clamp(1, self.count);
        let gaps = self.gap * (count - 1) as f32;
        (count, ((width - gaps) / count as f32).max(0.0))
    }
}

impl RenderNode for ColumnsBox {
    fn layout(&mut self, ctx: &mut LayoutCtx<'_>, constraints: BoxConstraints) -> Size {
        let children = ctx.children().to_vec();
        let width = if constraints.has_bounded_width() {
            constraints.max_width
        } else {
            // Nobody says how much room there is: as wide as the widest child
            // needs.
            let open = BoxConstraints::UNBOUNDED;
            let widest = children
                .iter()
                .map(|child| ctx.measure_child(*child, open).width)
                .fold(self.narrowest, f32::max);
            let gaps = self.gap * (self.count - 1) as f32;
            constraints.constrain_width(widest * self.count as f32 + gaps)
        };
        let (count, column) = self.fit(width);
        let rtl = ctx.direction() == TextDirection::Rtl;
        let mut y = 0.0;
        for (line, group) in children.chunks(count).enumerate() {
            if line > 0 {
                y += self.gap;
            }
            let cells: Vec<Cell> = (0..group.len())
                .map(|at| {
                    self.cells.get(line * count + at).copied().unwrap_or(Cell {
                        fills_width: true,
                        fills_height: false,
                        align: Align::Start,
                    })
                })
                .collect();
            let limits = |cell: &Cell, height: Option<f32>| {
                let least = if cell.fills_width { column } else { 0.0 };
                match height {
                    Some(height) => BoxConstraints::new(least, column, height, height),
                    None => BoxConstraints::new(least, column, 0.0, f32::INFINITY),
                }
            };
            let heights: Vec<f32> = group
                .iter()
                .zip(&cells)
                .map(|(child, cell)| ctx.measure_child(*child, limits(cell, None)).height)
                .collect();
            let tallest = heights.iter().copied().fold(0.0, f32::max);
            for (at, (child, cell)) in group.iter().zip(&cells).enumerate() {
                let height = cell.fills_height.then_some(tallest);
                let size = ctx.layout_child(*child, limits(cell, height));
                let free = |room: f32, own: f32| match cell.align {
                    Align::Center => (room - own).max(0.0) / 2.0,
                    Align::End => (room - own).max(0.0),
                    _ => 0.0,
                };
                let left = (column + self.gap) * at as f32 + free(column, size.width);
                let x = if rtl { width - left - size.width } else { left };
                ctx.place_child(*child, Point::new(x, y + free(tallest, size.height)));
            }
            y += tallest;
        }
        constraints.constrain(Size::new(width, y))
    }

    fn access(&self, node: &mut AccessNode) {
        node.role = AccessRole::Container;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(count: usize, narrowest: f32) -> ColumnsBox {
        ColumnsBox {
            count,
            narrowest,
            gap: 10.0,
            cells: Vec::new(),
        }
    }

    #[test]
    fn a_narrow_window_has_fewer_columns() {
        assert_eq!(grid(4, 200.0).fit(1000.0), (4, 242.5));
        assert_eq!(grid(4, 200.0).fit(830.0).0, 4);
        assert_eq!(grid(4, 200.0).fit(829.0).0, 3);
        assert_eq!(grid(4, 200.0).fit(50.0), (1, 50.0));
        assert_eq!(grid(3, 0.0).fit(50.0).0, 3);
    }

    #[test]
    fn a_size_never_leaves_the_room_there_is() {
        let shape = Shape {
            max_width: Some(300.0),
            open_height: Some(240.0),
            ..Shape::new(Wanted::Fixed(500.0), Wanted::Hug)
        };
        let room = BoxConstraints::new(0.0, 400.0, 0.0, f32::INFINITY);
        let (own, inner) = shape.constraints(room);
        assert_eq!((own.min_width, own.max_width), (400.0, 400.0));
        assert_eq!((inner.min_width, inner.max_width), (300.0, 300.0));
        assert_eq!((inner.min_height, inner.max_height), (240.0, 240.0));
        // With a height from outside the default one is not used.
        let room = BoxConstraints::new(0.0, 400.0, 0.0, 100.0);
        assert_eq!(shape.constraints(room).0.max_height, 100.0);
    }
}
